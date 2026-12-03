use crate::catalog::types::FixtureSlotKind;
use crate::housing_scene::ids::{ExteriorEntrance, ExteriorFixtureKind, HouseSize};
use crate::model::StoredHouseExterior;

use super::super::dye_picker::DyeSearchSlot;
use super::super::fixtures_shared::{
    FixturePickerSpec, FixtureSlotRowSpec, InlineDyeSlot, compute_fixture_label_width,
    draw_fixture_slot_row,
};
use super::super::theme;
use super::super::{EditorUiContext, EditorUiState};

pub(super) fn draw_main_structure_card(
    ui: &mut egui::Ui,
    size: HouseSize,
    fixtures: &mut StoredHouseExterior,
    changed: &mut bool,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
) {
    let lang = state.prefs.ui_lang;
    let plot_size = ExteriorEntrance::plot_size_index(size);
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::section_header(ui, None, lang.t("exterior.basic_fixtures_title"), |_| {});
        ui.add_space(theme::sp::XS + 1.0);

        let roof_lbl = lang.t("exterior.part_roof");
        let wall_lbl = lang.t("exterior.part_wall");
        let win_lbl = lang.t("exterior.part_window");
        let door_lbl = lang.t("exterior.part_door");
        let parts = [
            ExteriorPartRowSpec {
                ext_kind: ExteriorFixtureKind::Roof,
                slot_kind: FixtureSlotKind::Roof,
                plot_size_filter: plot_size,
                label: roof_lbl,
                tooltip: roof_lbl,
                id_salt: "mp_ext_roof",
            },
            ExteriorPartRowSpec {
                ext_kind: ExteriorFixtureKind::Wall,
                slot_kind: FixtureSlotKind::ExteriorWall,
                plot_size_filter: plot_size,
                label: wall_lbl,
                tooltip: wall_lbl,
                id_salt: "mp_ext_wall",
            },
            ExteriorPartRowSpec {
                ext_kind: ExteriorFixtureKind::Window,
                slot_kind: FixtureSlotKind::ExteriorWindow,
                plot_size_filter: None,
                label: win_lbl,
                tooltip: win_lbl,
                id_salt: "mp_ext_window",
            },
            ExteriorPartRowSpec {
                ext_kind: ExteriorFixtureKind::Door,
                slot_kind: FixtureSlotKind::ExteriorDoor,
                plot_size_filter: None,
                label: door_lbl,
                tooltip: door_lbl,
                id_salt: "mp_ext_door",
            },
        ];
        let labels: [&str; 4] = [
            parts[0].label,
            parts[1].label,
            parts[2].label,
            parts[3].label,
        ];
        let label_w = compute_fixture_label_width(ui, &labels, ui.available_width());

        for spec in parts {
            draw_exterior_part_row(ui, spec, label_w, fixtures, changed, state, data);
            ui.add_space(theme::sp::XS + 1.0);
        }
    });
}

pub(super) fn draw_decor_and_fence_card(
    ui: &mut egui::Ui,
    _size: HouseSize,
    fixtures: &mut StoredHouseExterior,
    changed: &mut bool,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
) {
    let lang = state.prefs.ui_lang;
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::section_header(ui, None, lang.t("exterior.optional_fixtures_title"), |_| {});
        ui.add_space(theme::sp::XS + 1.0);

        let roof_deco_lbl = lang.t("exterior.part_roof_decor");
        let placard_lbl = lang.t("exterior.part_placard");
        let fence_lbl = lang.t("exterior.part_fence");
        let parts = [
            ExteriorPartRowSpec {
                ext_kind: ExteriorFixtureKind::RoofDecor,
                slot_kind: FixtureSlotKind::RoofDeco,
                plot_size_filter: None,
                label: roof_deco_lbl,
                tooltip: roof_deco_lbl,
                id_salt: "mp_ext_roof_deco",
            },
            ExteriorPartRowSpec {
                ext_kind: ExteriorFixtureKind::WallDecor,
                slot_kind: FixtureSlotKind::WallDeco,
                plot_size_filter: None,
                label: lang.t("exterior.part_wall_decor"),
                tooltip: lang.t("exterior.part_wall_decor_tip"),
                id_salt: "mp_ext_wall_deco",
            },
            ExteriorPartRowSpec {
                ext_kind: ExteriorFixtureKind::Signboard,
                slot_kind: FixtureSlotKind::Placard,
                plot_size_filter: None,
                label: placard_lbl,
                tooltip: placard_lbl,
                id_salt: "mp_ext_signboard",
            },
            ExteriorPartRowSpec {
                ext_kind: ExteriorFixtureKind::Fence,
                slot_kind: FixtureSlotKind::Fence,
                plot_size_filter: None,
                label: fence_lbl,
                tooltip: fence_lbl,
                id_salt: "mp_ext_fence",
            },
        ];
        let labels: [&str; 4] = [
            parts[0].label,
            parts[1].label,
            parts[2].label,
            parts[3].label,
        ];
        let label_w = compute_fixture_label_width(ui, &labels, ui.available_width());

        for spec in parts {
            draw_exterior_part_row(ui, spec, label_w, fixtures, changed, state, data);
            ui.add_space(theme::sp::XS + 1.0);
        }
    });
}

struct ExteriorPartRowSpec<'a> {
    ext_kind: ExteriorFixtureKind,
    slot_kind: FixtureSlotKind,
    plot_size_filter: Option<u8>,
    label: &'a str,
    tooltip: &'a str,
    id_salt: &'a str,
}

fn draw_exterior_part_row(
    ui: &mut egui::Ui,
    spec: ExteriorPartRowSpec<'_>,
    label_w: f32,
    fixtures: &mut StoredHouseExterior,
    changed: &mut bool,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
) {
    let lang = state.prefs.ui_lang;
    let mut part_id = fixtures.part_id(spec.ext_kind);
    let mut part_stain = fixtures.part_stain(spec.ext_kind);
    let stain_salt = format!("{}_stain", spec.id_salt);
    if draw_fixture_slot_row(
        ui,
        FixtureSlotRowSpec {
            picker: FixturePickerSpec {
                id_salt: spec.id_salt,
                kind: spec.slot_kind,
                plot_size_filter: spec.plot_size_filter,
                lang,
            },
            label: spec.label,
            tooltip: spec.tooltip,
            label_w,
        },
        &mut part_id,
        Some(InlineDyeSlot {
            stain_salt: &stain_salt,
            stain: &mut part_stain,
            search_slot: DyeSearchSlot::FixtureExterior(spec.ext_kind),
        }),
        state,
        data,
    ) {
        fixtures.set_part_id(spec.ext_kind, part_id);
        fixtures.set_part_stain(spec.ext_kind, part_stain);
        *changed = true;
    }
}
