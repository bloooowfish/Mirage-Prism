mod cache;
mod palette;
mod popover;

use std::borrow::Cow;

use egui::{Color32, CornerRadius, FontId, Pos2, Rect, TextStyle, Vec2};

use crate::catalog::HousingCatalog;
use crate::housing_scene::ids::ExteriorFixtureKind;
use crate::i18n::{UiLanguage, shade_group_label as i18n_shade_group_label};

use super::EditorUiState;
use super::icons::{IconKind, paint_icon};
use super::theme;

#[cfg(test)]
pub(crate) use self::cache::collect_favorite_entries_with;
use self::palette::paint_swatch_box;
use self::popover::{StainPopoverSpec, handle_stain_popover};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DyeSearchSlot {
    Inspector,
    FixtureWindow,
    FixtureDoor,
    FixtureExterior(ExteriorFixtureKind),
}

pub struct DyePickerEnv<'a> {
    pub catalog: Option<&'a HousingCatalog>,
}

pub fn shade_group_label_for(lang: UiLanguage, shade: u8) -> &'static str {
    i18n_shade_group_label(lang, shade)
}

#[cfg(test)]
pub fn shade_group_label(shade: u8) -> &'static str {
    shade_group_label_for(UiLanguage::Ko, shade)
}

pub fn stain_color32(stain_id: u8, catalog: Option<&HousingCatalog>) -> Color32 {
    if stain_id == 0 {
        return theme::GLASS_INPUT_BG;
    }
    if let Some(entry) = catalog.and_then(|c| c.stain_by_id(stain_id)) {
        return Color32::from_rgb(entry.srgb[0], entry.srgb[1], entry.srgb[2]);
    }
    theme::GLASS_TEXT_DIM
}

pub(super) fn stain_display_name_cow(
    lang: UiLanguage,
    stain_id: u8,
    catalog: Option<&HousingCatalog>,
) -> Cow<'_, str> {
    if stain_id == 0 {
        return Cow::Borrowed(lang.t("dye.no_dye"));
    }
    if let Some(entry) = catalog.and_then(|c| c.stain_by_id(stain_id)) {
        return Cow::Borrowed(&entry.name);
    }
    let id_str = stain_id.to_string();
    Cow::Owned(lang.tf("dye.fallback_id", &[("id", &id_str)]))
}

pub fn stain_display_name_for(
    lang: UiLanguage,
    stain_id: u8,
    catalog: Option<&HousingCatalog>,
) -> String {
    stain_display_name_cow(lang, stain_id, catalog).into_owned()
}

#[cfg(test)]
pub fn stain_display_name(stain_id: u8, catalog: Option<&HousingCatalog>) -> String {
    stain_display_name_for(UiLanguage::Ko, stain_id, catalog)
}

pub(crate) fn stain_trigger_tooltip(
    lang: UiLanguage,
    stain: Option<u8>,
    name: &str,
    clear_on_secondary_click: bool,
) -> String {
    match stain {
        Some(id) if id != 0 && clear_on_secondary_click => {
            let hint = lang.t("dye.trigger_hint_clear");
            format!("{name} (#{id}) — {hint}")
        }
        Some(id) if id != 0 => {
            let hint = lang.t("dye.trigger_hint_pick");
            format!("{name} (#{id}) — {hint}")
        }
        None if clear_on_secondary_click => {
            let hint = lang.t("dye.trigger_hint_clear");
            format!("{name} — {hint}")
        }
        _ => {
            let hint = lang.t("dye.trigger_hint_pick");
            format!("{name} — {hint}")
        }
    }
}

fn attach_lazy_trigger_tooltip(
    resp: egui::Response,
    lang: UiLanguage,
    stain: Option<u8>,
    catalog: Option<&HousingCatalog>,
    clear_on_secondary_click: bool,
) -> egui::Response {
    resp.on_hover_ui(move |ui| {
        let name = match stain {
            Some(id) => stain_display_name_cow(lang, id, catalog),
            None => Cow::Borrowed(lang.t("inspector.batch_dye_mixed")),
        };
        ui.label(stain_trigger_tooltip(
            lang,
            stain,
            name.as_ref(),
            clear_on_secondary_click,
        ));
    })
}

/// Renders a compact swatch button + popover palette for selecting a housing `Stain` (`0`..=`255`).
pub fn draw_stain_swatch_popover(
    ui: &mut egui::Ui,
    id_salt: &str,
    current_stain: u8,
    search_slot: DyeSearchSlot,
    state: &mut EditorUiState,
    env: &DyePickerEnv<'_>,
) -> Option<u8> {
    let lang = state.prefs.ui_lang;
    let btn_resp = draw_stain_trigger_button(ui, Some(current_stain), env.catalog, lang, true);
    handle_stain_popover(
        ui,
        StainPopoverSpec {
            id_salt,
            current_stain,
            search_slot,
            clear_on_secondary_click: true,
        },
        &btn_resp,
        state,
        env,
    )
}

/// Dye shared by every editable selected item: `Some(Some(id))` when they all
/// match, `Some(None)` when they differ, `None` when nothing is editable.
pub fn shared_stain(stains: impl IntoIterator<Item = u8>) -> Option<Option<u8>> {
    let mut iter = stains.into_iter();
    let first = iter.next()?;
    Some(iter.all(|s| s == first).then_some(first))
}

/// Batch variant of [`draw_stain_swatch_popover`] for multi-selection: the
/// trigger shows `shared_stain` (the dye every eligible item already has, or
/// "Mixed" when they differ) and supports right-click to clear all eligible
/// selected items to "No Dye".
pub fn draw_batch_stain_swatch_popover(
    ui: &mut egui::Ui,
    id_salt: &str,
    shared_stain: Option<u8>,
    state: &mut EditorUiState,
    env: &DyePickerEnv<'_>,
) -> Option<u8> {
    let lang = state.prefs.ui_lang;
    let current_stain = shared_stain.unwrap_or(0);
    let btn_resp = draw_stain_trigger_button(ui, shared_stain, env.catalog, lang, true);
    handle_stain_popover(
        ui,
        StainPopoverSpec {
            id_salt,
            current_stain,
            search_slot: DyeSearchSlot::Inspector,
            clear_on_secondary_click: true,
        },
        &btn_resp,
        state,
        env,
    )
}

/// Renders an inline square dye swatch button (`side x side`) + popover palette for fixture rows.
pub fn draw_stain_swatch_square_popover(
    ui: &mut egui::Ui,
    id_salt: &str,
    current_stain: u8,
    side: f32,
    search_slot: DyeSearchSlot,
    state: &mut EditorUiState,
    env: &DyePickerEnv<'_>,
) -> Option<u8> {
    let lang = state.prefs.ui_lang;
    let btn_resp = draw_stain_square_button(ui, current_stain, side, env.catalog, lang);
    handle_stain_popover(
        ui,
        StainPopoverSpec {
            id_salt,
            current_stain,
            search_slot,
            clear_on_secondary_click: true,
        },
        &btn_resp,
        state,
        env,
    )
}

pub(super) fn active_body_font_size(ui: &egui::Ui) -> f32 {
    ui.style()
        .text_styles
        .get(&TextStyle::Body)
        .map(|f| f.size)
        .unwrap_or(super::DEFAULT_FONT_SIZE_PX)
}

pub(super) fn dye_swatch_size_for(font_size_px: f32) -> f32 {
    (super::panel_font_size_px(font_size_px) * 1.8)
        .round()
        .clamp(21.0, 24.0)
}

fn draw_stain_trigger_button(
    ui: &mut egui::Ui,
    stain: Option<u8>,
    catalog: Option<&HousingCatalog>,
    lang: UiLanguage,
    clear_on_secondary_click: bool,
) -> egui::Response {
    let swatch_id = stain.unwrap_or(0);
    let name = match stain {
        Some(id) => stain_display_name_cow(lang, id, catalog),
        None => Cow::Borrowed(lang.t("inspector.batch_dye_mixed")),
    };
    let font_sz = active_body_font_size(ui);
    let btn_h = theme::control_h(ui);
    let desired = Vec2::new(ui.available_width().max(48.0), btn_h);
    let (rect, resp) = ui.allocate_exact_size(desired, egui::Sense::click());
    let painter = ui.painter();

    let bg = if resp.is_pointer_button_down_on() {
        theme::GLASS_FILL_PRESSED
    } else if resp.hovered() {
        theme::GLASS_FILL_HOVER
    } else {
        theme::GLASS_FILL_SUBTLE
    };
    let cr = CornerRadius::same(theme::radius::CTRL);
    painter.rect_filled(rect, cr, bg);

    let swatch_side = (btn_h - theme::sp::S).clamp(12.0, 20.0);
    let swatch_rect = Rect::from_center_size(
        Pos2::new(
            rect.left() + theme::sp::S + swatch_side * 0.5,
            rect.center().y,
        ),
        Vec2::splat(swatch_side),
    );
    paint_swatch_box(painter, swatch_rect, swatch_id, catalog, false);

    let chevron_side = (font_sz * 0.72).clamp(9.0, 15.0);
    let chevron_center = Pos2::new(
        rect.right() - theme::sp::M - chevron_side * 0.5,
        rect.center().y,
    );
    let chevron_rect = Rect::from_center_size(chevron_center, Vec2::splat(chevron_side));
    paint_icon(
        painter,
        chevron_rect,
        IconKind::ChevronDown,
        theme::GLASS_MUTED,
    );

    let text_left = swatch_rect.right() + theme::sp::M;
    let text_clip = Rect::from_min_max(
        Pos2::new(text_left, rect.top() + 1.0),
        Pos2::new(
            (chevron_rect.left() - theme::sp::S).max(text_left),
            rect.bottom() - 1.0,
        ),
    );
    let text_pos = Pos2::new(text_left, rect.center().y);
    painter.with_clip_rect(text_clip).text(
        text_pos,
        egui::Align2::LEFT_CENTER,
        name.as_ref(),
        FontId::proportional(font_sz),
        if stain.is_none_or(|id| id == 0) {
            theme::GLASS_MUTED
        } else {
            theme::GLASS_TEXT
        },
    );
    attach_lazy_trigger_tooltip(resp, lang, stain, catalog, clear_on_secondary_click)
}

fn draw_stain_square_button(
    ui: &mut egui::Ui,
    stain_id: u8,
    side: f32,
    catalog: Option<&HousingCatalog>,
    lang: UiLanguage,
) -> egui::Response {
    let resp = theme::swatch_chip(
        ui,
        stain_color32(stain_id, catalog),
        stain_id == 0,
        false,
        side.max(theme::control_h(ui)),
    );
    attach_lazy_trigger_tooltip(resp, lang, Some(stain_id), catalog, true)
}
