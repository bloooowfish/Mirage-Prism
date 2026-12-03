use std::sync::Arc;

use egui::{RichText, Vec2};

use crate::assets::exd_fast::ExhLang;
use crate::catalog::HousingCatalog;
use crate::catalog::search::fold_text;
use crate::catalog::types::FixtureSlotKind;
use crate::i18n::UiLanguage;

use super::dye_picker::{DyePickerEnv, DyeSearchSlot, draw_stain_swatch_square_popover};
use super::icons::IconKind;
use super::picker_flyout::{
    FlyoutAnchor, FlyoutSpec, PickerListRow, draw_flyout_search_box, draw_picker_list_row,
    show_picker_flyout,
};
use super::theme::{self, Thumb};
use super::{EditorUiContext, EditorUiState, GLASS_MUTED, draw_icon_tile, matches_folded_query};

pub(crate) const THREE_COL_FIXTURES_THRESHOLD: f32 = 960.0;
pub(crate) const TWO_COL_FIXTURES_THRESHOLD: f32 = 580.0;
pub(super) const FIXTURE_LABEL_MAX_RATIO: f32 = 0.42;

pub(super) fn draw_column_slot(
    ui: &mut egui::Ui,
    width: f32,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    ui.allocate_ui_with_layout(
        Vec2::new(width, 0.0),
        egui::Layout::top_down(egui::Align::Min),
        |ui| {
            ui.set_width(width);
            ui.set_max_width(width);
            add_contents(ui);
        },
    );
}

pub(super) fn compute_fixture_label_width(ui: &egui::Ui, labels: &[&str], avail_w: f32) -> f32 {
    let measured = theme::measure_max_label_width(ui, labels) + theme::sp::S;
    measured.min((avail_w * FIXTURE_LABEL_MAX_RATIO).max(24.0))
}

pub(super) fn draw_labeled_combo_row(
    ui: &mut egui::Ui,
    label: &str,
    label_w: f32,
    stacked: bool,
    draw_combo: impl FnOnce(&mut egui::Ui, f32),
) {
    let avail_w = ui.available_width();
    let gap = theme::sp::M;
    if stacked {
        ui.label(RichText::new(label).small().color(GLASS_MUTED));
        draw_combo(ui, avail_w.max(80.0));
    } else {
        let combo_w = (avail_w - label_w - gap).max(80.0);
        let row_h = theme::control_h(ui);
        ui.allocate_ui_with_layout(
            Vec2::new(avail_w, row_h),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = gap;
                ui.allocate_ui_with_layout(
                    Vec2::new(label_w, row_h),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.add(
                            egui::Label::new(RichText::new(label).color(theme::GLASS_TEXT_DIM))
                                .truncate(),
                        );
                    },
                );
                draw_combo(ui, combo_w);
            },
        );
    }
}

pub(super) struct FixturePickerSpec<'a> {
    pub id_salt: &'a str,
    pub kind: FixtureSlotKind,
    pub plot_size_filter: Option<u8>,
    pub lang: UiLanguage,
}

pub(super) struct InlineDyeSlot<'a> {
    pub stain_salt: &'a str,
    pub stain: &'a mut u8,
    pub search_slot: DyeSearchSlot,
}

pub(super) struct FixtureSlotRowSpec<'a> {
    pub picker: FixturePickerSpec<'a>,
    pub label: &'a str,
    pub tooltip: &'a str,
    pub label_w: f32,
}

#[derive(Clone, PartialEq, Eq)]
struct FixturePickerCacheKey {
    kind: FixtureSlotKind,
    plot_size_filter: Option<u8>,
    catalog_len: usize,
    lang: ExhLang,
    query: String,
}

#[derive(Clone)]
struct FixturePickerCache {
    key: FixturePickerCacheKey,
    indices: Arc<Vec<usize>>,
}

pub(super) fn cached_filtered_fixture_indices(
    ui: &egui::Ui,
    cache_id: egui::Id,
    catalog: &HousingCatalog,
    kind: FixtureSlotKind,
    plot_size_filter: Option<u8>,
    search: &str,
) -> Arc<Vec<usize>> {
    let key = FixturePickerCacheKey {
        kind,
        plot_size_filter,
        catalog_len: catalog.fixtures.len(),
        lang: catalog.active_lang,
        query: search.to_owned(),
    };
    if let Some(hit) = ui.data(|d| {
        d.get_temp::<FixturePickerCache>(cache_id)
            .filter(|c| c.key == key)
            .map(|c| c.indices)
    }) {
        return hit;
    }
    let q = fold_text(search);
    let indices = Arc::new(
        catalog
            .fixtures
            .iter()
            .enumerate()
            .filter(|(_, f)| f.kind == kind)
            .filter(|(_, f)| {
                plot_size_filter.is_none()
                    || f.plot_size.is_none()
                    || f.plot_size == plot_size_filter
            })
            .filter(|(_, f)| {
                if q.is_empty() {
                    true
                } else {
                    let id_str = f.fixture_id.to_string();
                    matches_folded_query(&f.name_folded, &f.alias_folded, &f.chosung, &id_str, &q)
                }
            })
            .map(|(idx, _)| idx)
            .collect(),
    );
    ui.data_mut(|d| {
        d.insert_temp(
            cache_id,
            FixturePickerCache {
                key,
                indices: Arc::clone(&indices),
            },
        );
    });
    indices
}

pub(super) struct FixturePopupCtx<'a> {
    pub id_salt: &'a str,
    pub popup_id: egui::Id,
    pub kind: FixtureSlotKind,
    pub plot_size_filter: Option<u8>,
    pub lang: UiLanguage,
    pub default_lbl: &'a str,
    pub row_h: f32,
    pub icon_side: f32,
    pub scroll_max_h: f32,
}

pub(super) fn draw_fixture_slot_row(
    ui: &mut egui::Ui,
    spec: FixtureSlotRowSpec<'_>,
    current_id: &mut u32,
    inline_dye: Option<InlineDyeSlot<'_>>,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
) -> bool {
    let FixtureSlotRowSpec {
        picker,
        label,
        tooltip,
        label_w,
    } = spec;
    let FixturePickerSpec {
        id_salt,
        kind,
        plot_size_filter,
        lang,
    } = picker;
    let popup_id = ui.make_persistent_id(id_salt);
    let was_open = ui.memory(|m| m.is_popup_open(popup_id));
    let default_lbl = lang.t("fixtures.default_zero");
    let (current_name, current_icon) =
        resolve_current_fixture(data.catalog, kind, *current_id, default_lbl, lang);

    let ctrl_h = theme::control_h(ui);
    let row_h = theme::row_h(ui);
    let icon_side = theme::thumb(Thumb::Row);
    let gap = theme::sp::S;
    let avail_w = ui.available_width();
    let icon_reserve = ctrl_h + gap;
    let dye_reserve = if inline_dye.is_some() {
        ctrl_h + gap
    } else {
        0.0
    };
    let max_lbl_w = (avail_w - icon_reserve - dye_reserve - gap - 56.0)
        .max(24.0)
        .min((avail_w * FIXTURE_LABEL_MAX_RATIO).max(24.0));
    let eff_lbl_w = label_w.min(max_lbl_w).max(24.0);
    let dropdown_w = (avail_w - icon_reserve - eff_lbl_w - gap - dye_reserve).max(48.0);
    let pick_tip = lang.t("fixtures.select_fixture_tip");

    let mut dye_changed = false;
    let mut trigger_clicked = false;
    let trigger_resp = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            draw_icon_tile(
                ui,
                data.icon_atlas,
                data.icon_atlas_texture_id,
                data.frame_index,
                current_icon,
                Vec2::splat(ctrl_h),
            );
            ui.allocate_ui_with_layout(
                Vec2::new(eff_lbl_w, ctrl_h),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    let lbl = ui.add(
                        egui::Label::new(RichText::new(label).color(theme::GLASS_TEXT_DIM))
                            .truncate(),
                    );
                    if !tooltip.is_empty() {
                        lbl.on_hover_text(tooltip);
                    }
                },
            );
            let resp = theme::dropdown_box_button(
                ui,
                &current_name,
                Vec2::new(dropdown_w, ctrl_h),
                pick_tip,
            );
            if resp.clicked() {
                trigger_clicked = true;
            }
            if let Some(dye) = inline_dye {
                let dye_env = DyePickerEnv {
                    catalog: data.catalog,
                };
                if let Some(next_stain) = draw_stain_swatch_square_popover(
                    ui,
                    dye.stain_salt,
                    *dye.stain,
                    ctrl_h,
                    dye.search_slot,
                    state,
                    &dye_env,
                ) && next_stain != *dye.stain
                {
                    *dye.stain = next_stain;
                    dye_changed = true;
                }
            }
            resp
        })
        .inner;

    let mut just_opened = false;
    if trigger_clicked {
        if !was_open {
            state.fixtures.picker_search.clear();
        }
        ui.memory_mut(|m| m.toggle_popup(popup_id));
        just_opened = !was_open;
    }

    let mut changed = false;
    let flyout_spec = FlyoutSpec {
        popup_id,
        title: label,
        anchor: FlyoutAnchor::BesideBottomOverlay,
        inner_width: 268.0,
        font_size_px: state.prefs.font_size_px,
        lang,
        just_opened,
    };
    show_picker_flyout(ui, &trigger_resp, &flyout_spec, |ui, scroll_max_h| {
        let popup_ctx = FixturePopupCtx {
            id_salt,
            popup_id,
            kind,
            plot_size_filter,
            lang,
            default_lbl,
            row_h,
            icon_side,
            scroll_max_h,
        };
        changed = draw_fixture_picker_popup_contents(
            ui,
            popup_ctx,
            current_id,
            &mut state.fixtures.picker_search,
            data,
        );
    });
    changed || dye_changed
}

fn resolve_current_fixture(
    catalog: Option<&HousingCatalog>,
    kind: FixtureSlotKind,
    current_id: u32,
    default_lbl: &str,
    lang: UiLanguage,
) -> (String, u32) {
    let current_entry = catalog.and_then(|c| {
        c.fixtures_by_kind(kind)
            .find(|f| f.fixture_id == current_id)
    });
    let current_name = current_entry.map(|f| f.name.clone()).unwrap_or_else(|| {
        if current_id == 0 {
            default_lbl.to_owned()
        } else {
            let id_str = current_id.to_string();
            lang.tf("fixtures.fixture_fallback", &[("id", &id_str)])
        }
    });
    let current_icon = current_entry.map(|f| f.icon_id).unwrap_or(0);
    (current_name, current_icon)
}

pub(super) fn draw_fixture_picker_popup_contents(
    ui: &mut egui::Ui,
    ctx: FixturePopupCtx<'_>,
    current_id: &mut u32,
    search: &mut String,
    data: &mut EditorUiContext<'_>,
) -> bool {
    let FixturePopupCtx {
        id_salt,
        popup_id,
        kind,
        plot_size_filter,
        lang,
        default_lbl,
        row_h,
        icon_side,
        scroll_max_h,
    } = ctx;
    draw_flyout_search_box(
        ui,
        search,
        lang.t("fixtures.search_hint"),
        lang.t("dye.clear_search"),
    );
    let mut changed = false;
    if theme::icon_text_full_width_button(
        ui,
        *current_id == 0,
        IconKind::NoDye,
        default_lbl,
        theme::GLASS_MUTED,
        default_lbl,
    )
    .clicked()
        && *current_id != 0
    {
        *current_id = 0;
        changed = true;
    }
    theme::hairline(ui);

    let Some(cat) = data.catalog else {
        ui.colored_label(GLASS_MUTED, lang.t("fixtures.loading_catalog"));
        return changed;
    };
    let filtered = cached_filtered_fixture_indices(
        ui,
        popup_id.with("cache"),
        cat,
        kind,
        plot_size_filter,
        search,
    );

    if filtered.is_empty() && !search.trim().is_empty() {
        ui.colored_label(GLASS_MUTED, lang.t("common.no_search_results"));
        return changed;
    }

    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = theme::sp::XS + 1.0;
        theme::VScroll::new((id_salt, "scroll"))
            .max_height(scroll_max_h)
            .auto_shrink([false, true])
            .show_rows(ui, row_h, filtered.len(), |ui, range| {
                ui.set_min_width(ui.available_width());
                for &idx in &filtered[range] {
                    let entry = &cat.fixtures[idx];
                    let tip = format!("{} (#{})", entry.name, entry.fixture_id);
                    if draw_picker_list_row(
                        ui,
                        data,
                        PickerListRow {
                            row_h,
                            icon_side,
                            icon_id: entry.icon_id,
                            label: &entry.name,
                            tooltip: &tip,
                            selected: *current_id == entry.fixture_id,
                        },
                    ) && *current_id != entry.fixture_id
                    {
                        *current_id = entry.fixture_id;
                        changed = true;
                    }
                }
            });
    });
    changed
}
