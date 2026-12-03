use std::borrow::Cow;
use std::sync::Arc;

use egui::{
    Align2, Color32, CornerRadius, FontId, Frame, Margin, Pos2, Rect, RichText, Stroke, TextStyle,
    Vec2,
};

use crate::catalog::HousingCatalog;
use crate::catalog::search::fold_text;
use crate::catalog::types::StainEntry;
use crate::housing_scene::ids::ExteriorFixtureKind;
use crate::i18n::{UiLanguage, shade_group_label as i18n_shade_group_label};

use super::icons::{IconKind, paint_icon};
use super::theme::{self, ButtonTone};
use super::{DyeFavMenuState, EditorUiState, matches_folded_query};

const SHADE_ORDER: [u8; 8] = [2, 4, 5, 6, 7, 8, 9, 10];
const SWATCH_COLS: usize = 8;
const SWATCH_TO_SCROLL_GAP: f32 = 10.0;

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

#[derive(Default)]
struct PaletteOutcome {
    picked: Option<u8>,
    right_clicked: Option<(u8, Pos2)>,
}

impl PaletteOutcome {
    fn merge(&mut self, other: Self) {
        if other.picked.is_some() {
            self.picked = other.picked;
        }
        if other.right_clicked.is_some() {
            self.right_clicked = other.right_clicked;
        }
    }
}

struct SwatchGridCtx<'a> {
    current_stain: u8,
    favorite_stains: &'a [u8],
    suppress_instant_tip: bool,
    swatch_size: f32,
    lang: UiLanguage,
}

#[derive(Clone, PartialEq, Eq)]
struct DyePaletteCacheKey {
    stains_hash: u64,
    catalog_len: usize,
    query_folded: String,
    favorites_hash: u64,
}

#[derive(Clone)]
struct DyePaletteGroups {
    favs: Vec<u8>,
    shades: [Vec<u8>; SHADE_ORDER.len()],
    others: Vec<u8>,
}

#[derive(Clone)]
struct DyePaletteCache {
    key: DyePaletteCacheKey,
    groups: Arc<DyePaletteGroups>,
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

fn stain_display_name_cow(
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

fn is_fav_menu_for(menu: &Option<DyeFavMenuState>, id_salt: &str) -> bool {
    menu.as_ref().is_some_and(|m| m.popup_salt == id_salt)
}

fn clear_stale_fav_menu(menu: &mut Option<DyeFavMenuState>, id_salt: &str) {
    if is_fav_menu_for(menu, id_salt) {
        *menu = None;
    }
}

#[derive(Clone, Copy)]
struct StainPopoverSpec<'a> {
    id_salt: &'a str,
    current_stain: u8,
    search_slot: DyeSearchSlot,
}

fn stain_trigger_tooltip(lang: UiLanguage, stain_id: u8, name: &str) -> String {
    if stain_id != 0 {
        let hint = lang.t("dye.trigger_hint_clear");
        format!("{name} (#{stain_id}) — {hint}")
    } else {
        let hint = lang.t("dye.trigger_hint_pick");
        format!("{name} — {hint}")
    }
}

fn attach_lazy_trigger_tooltip(
    resp: egui::Response,
    lang: UiLanguage,
    stain_id: u8,
    catalog: Option<&HousingCatalog>,
) -> egui::Response {
    resp.on_hover_ui(|ui| {
        let name = stain_display_name_cow(lang, stain_id, catalog);
        ui.label(stain_trigger_tooltip(lang, stain_id, name.as_ref()));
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
    let btn_resp = draw_stain_trigger_button(ui, current_stain, env.catalog, lang);
    handle_stain_popover(
        ui,
        StainPopoverSpec {
            id_salt,
            current_stain,
            search_slot,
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
        },
        &btn_resp,
        state,
        env,
    )
}

struct DyePopoverPlacement {
    pos: Pos2,
    pivot: Align2,
    popup_w: f32,
    swatch_size: f32,
    scroll_max_h: f32,
    is_inspector_flyout: bool,
}

struct DyePaletteViewSpec {
    current_stain: u8,
    suppress_instant_tip: bool,
    swatch_size: f32,
    lang: UiLanguage,
    scroll_max_h: f32,
}

fn compute_dye_popover_placement(
    ui: &egui::Ui,
    btn_resp: &egui::Response,
    search_slot: DyeSearchSlot,
    font_size_px: f32,
) -> DyePopoverPlacement {
    let swatch_size = dye_swatch_size_for(font_size_px);
    let grid_w = SWATCH_COLS as f32 * swatch_size + (SWATCH_COLS - 1) as f32 * theme::sp::S;
    let popup_w = grid_w + SWATCH_TO_SCROLL_GAP + theme::SCROLL_BAR_W;
    let outer_w = popup_w + theme::sp::L * 2.0;
    let screen = ui.ctx().screen_rect();
    let edge = 8.0_f32;
    let gap = 8.0_f32;

    if search_slot == DyeSearchSlot::Inspector {
        let anchor = ui
            .ctx()
            .memory(|m| m.area_rect(egui::Id::new("mp_hud_inspector_card")))
            .unwrap_or(btn_resp.rect);
        let min_top = screen.top() + 48.0;
        let max_bottom = (screen.bottom() - edge).max(min_top + 180.0);
        let flyout_right =
            (anchor.left() - gap).max((screen.left() + edge + outer_w).min(screen.right() - edge));
        let flyout_bottom = anchor.bottom().max(min_top + 320.0).min(max_bottom);
        let avail_h = (flyout_bottom - min_top).max(180.0);
        let scroll_max_h = (avail_h - 116.0).clamp(140.0, 360.0);
        return DyePopoverPlacement {
            pos: Pos2::new(flyout_right, flyout_bottom),
            pivot: Align2::RIGHT_BOTTOM,
            popup_w,
            swatch_size,
            scroll_max_h,
            is_inspector_flyout: true,
        };
    }

    let space_below = (screen.bottom() - edge - btn_resp.rect.bottom()).max(0.0);
    let space_above = (btn_resp.rect.top() - (screen.top() + edge)).max(0.0);
    let x = btn_resp.rect.left().clamp(
        screen.left() + edge,
        (screen.right() - outer_w - edge).max(screen.left() + edge),
    );
    if space_below < 260.0 && space_above > space_below {
        let scroll_max_h = (space_above - 104.0).clamp(120.0, 300.0);
        DyePopoverPlacement {
            pos: Pos2::new(x, btn_resp.rect.top() - 4.0),
            pivot: Align2::LEFT_BOTTOM,
            popup_w,
            swatch_size,
            scroll_max_h,
            is_inspector_flyout: false,
        }
    } else {
        let scroll_max_h = (space_below - 104.0).clamp(120.0, 300.0);
        DyePopoverPlacement {
            pos: Pos2::new(x, btn_resp.rect.bottom() + 4.0),
            pivot: Align2::LEFT_TOP,
            popup_w,
            swatch_size,
            scroll_max_h,
            is_inspector_flyout: false,
        }
    }
}

fn draw_flyout_header(ui: &mut egui::Ui, lang: UiLanguage) -> bool {
    let mut close = false;
    egui::Sides::new().show(
        ui,
        |ui| {
            ui.label(
                RichText::new(lang.t("inspector.dye"))
                    .small()
                    .strong()
                    .color(theme::GLASS_TEXT),
            );
        },
        |ui| {
            if theme::icon_btn(
                ui,
                IconKind::Close,
                ButtonTone::Ghost,
                true,
                lang.t("hud.close_esc"),
            )
            .clicked()
            {
                close = true;
            }
        },
    );
    ui.add_space(theme::sp::XS);
    close
}

fn search_text_for_slot(state: &mut EditorUiState, slot: DyeSearchSlot) -> &mut String {
    match slot {
        DyeSearchSlot::Inspector => &mut state.inspector.dye_search,
        DyeSearchSlot::FixtureWindow => &mut state.fixtures.window_stain_search,
        DyeSearchSlot::FixtureDoor => &mut state.fixtures.door_stain_search,
        DyeSearchSlot::FixtureExterior(kind) => state.fixtures.exterior_stain_search_mut(kind),
    }
}

fn handle_stain_popover(
    ui: &mut egui::Ui,
    spec: StainPopoverSpec<'_>,
    btn_resp: &egui::Response,
    state: &mut EditorUiState,
    env: &DyePickerEnv<'_>,
) -> Option<u8> {
    let StainPopoverSpec {
        id_salt,
        current_stain,
        search_slot,
    } = spec;
    let lang = state.prefs.ui_lang;
    let popup_id = ui.make_persistent_id(id_salt);
    let was_open = ui.memory(|m| m.is_popup_open(popup_id));

    if btn_resp.secondary_clicked() {
        if was_open {
            ui.memory_mut(|m| m.close_popup());
        }
        state.modals.dye_fav_menu = None;
        return Some(0);
    }

    let mut just_opened = false;
    if btn_resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(popup_id));
        just_opened = !was_open;
    }

    if !ui.memory(|m| m.is_popup_open(popup_id)) {
        clear_stale_fav_menu(&mut state.modals.dye_fav_menu, id_salt);
        return None;
    }

    let mut fav_menu_open = is_fav_menu_for(&state.modals.dye_fav_menu, id_salt);
    if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        if fav_menu_open {
            state.modals.dye_fav_menu = None;
            fav_menu_open = false;
        } else {
            ui.memory_mut(|m| m.close_popup());
            clear_stale_fav_menu(&mut state.modals.dye_fav_menu, id_salt);
            return None;
        }
    }

    let font_size_px = state.prefs.font_size_px;
    let placement = compute_dye_popover_placement(ui, btn_resp, search_slot, font_size_px);
    let mut picked = None;
    let mut just_opened_fav_menu = false;
    let mut close_requested = false;

    let area_resp = egui::Area::new(popup_id)
        .order(egui::Order::Foreground)
        .fixed_pos(placement.pos)
        .pivot(placement.pivot)
        .constrain(true)
        .interactable(true)
        .show(ui.ctx(), |area_ui| {
            egui::Frame::popup(area_ui.style())
                .inner_margin(Margin::same(theme::sp::L as i8))
                .show(area_ui, |ui| {
                    super::apply_panel_compact_style(ui.style_mut(), font_size_px);
                    ui.set_width(placement.popup_w);
                    ui.set_min_width(placement.popup_w);
                    ui.set_max_width(placement.popup_w);
                    if placement.is_inspector_flyout && draw_flyout_header(ui, lang) {
                        close_requested = true;
                    }
                    let view_spec = DyePaletteViewSpec {
                        current_stain,
                        suppress_instant_tip: state.modals.dye_fav_menu.is_some(),
                        swatch_size: placement.swatch_size,
                        lang,
                        scroll_max_h: placement.scroll_max_h,
                    };
                    let favorite_stains = state.prefs.favorite_stains.clone();
                    let search = search_text_for_slot(state, search_slot);
                    let outcome = draw_dye_palette_contents(
                        ui,
                        env.catalog,
                        search,
                        &favorite_stains,
                        &view_spec,
                    );
                    if let Some(new_stain) = outcome.picked {
                        picked = Some(new_stain);
                        state.modals.dye_fav_menu = None;
                        if !placement.is_inspector_flyout {
                            ui.memory_mut(|m| m.close_popup());
                        }
                    } else if let Some((stain_id, pos)) = outcome.right_clicked {
                        state.modals.dye_fav_menu = Some(DyeFavMenuState {
                            popup_salt: id_salt.to_owned(),
                            stain_id,
                            pos,
                        });
                        just_opened_fav_menu = true;
                    }
                });
        });

    if close_requested
        || (!just_opened
            && !fav_menu_open
            && !just_opened_fav_menu
            && area_resp.response.clicked_elsewhere()
            && btn_resp.clicked_elsewhere())
    {
        ui.memory_mut(|m| m.close_popup());
        clear_stale_fav_menu(&mut state.modals.dye_fav_menu, id_salt);
        return picked;
    }

    if !ui.memory(|m| m.is_popup_open(popup_id)) {
        clear_stale_fav_menu(&mut state.modals.dye_fav_menu, id_salt);
        return picked;
    }

    if is_fav_menu_for(&state.modals.dye_fav_menu, id_salt) {
        draw_dye_fav_context_menu(
            ui,
            id_salt,
            popup_id,
            btn_resp,
            just_opened_fav_menu,
            state,
            env,
        );
    }

    picked
}

fn draw_dye_fav_context_menu(
    ui: &mut egui::Ui,
    id_salt: &str,
    popup_id: egui::Id,
    btn_resp: &egui::Response,
    just_opened: bool,
    state: &mut EditorUiState,
    env: &DyePickerEnv<'_>,
) {
    let Some(menu) = state.modals.dye_fav_menu.clone() else {
        return;
    };
    let lang = state.prefs.ui_lang;
    let is_fav = state.prefs.favorite_stains.contains(&menu.stain_id);
    let stain_name = stain_display_name_for(lang, menu.stain_id, env.catalog);
    let menu_w = (active_body_font_size(ui) * 12.5)
        .round()
        .clamp(168.0, 240.0);
    let mut toggled = false;

    let area_resp = egui::Area::new(egui::Id::new(("mp_dye_fav_menu", id_salt)))
        .order(egui::Order::Tooltip)
        .fixed_pos(menu.pos)
        .show(ui.ctx(), |ui| {
            fav_menu_frame().show(ui, |ui| {
                ui.set_min_width(menu_w);
                ui.set_max_width(menu_w + 48.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = theme::sp::M;
                    let (swatch_rect, _) =
                        ui.allocate_exact_size(Vec2::splat(16.0), egui::Sense::hover());
                    paint_swatch_box(ui.painter(), swatch_rect, menu.stain_id, env.catalog, false);
                    ui.label(RichText::new(&stain_name).strong().color(theme::GLASS_TEXT));
                    ui.label(
                        RichText::new(format!("(#{})", menu.stain_id))
                            .small()
                            .color(theme::GLASS_MUTED),
                    );
                });
                ui.add_space(theme::sp::M);
                let (icon, label, color) = if is_fav {
                    (
                        IconKind::Close,
                        lang.t("dye.remove_favorite"),
                        theme::GLASS_MUTED,
                    )
                } else {
                    (
                        IconKind::Star,
                        lang.t("dye.add_favorite"),
                        theme::GLASS_AMBER,
                    )
                };
                if theme::icon_text_full_width_button(ui, false, icon, label, color, "").clicked() {
                    toggled = true;
                }
            });
        });

    if toggled {
        state.toggle_favorite_stain(menu.stain_id);
        state.modals.dye_fav_menu = None;
        return;
    }

    if !just_opened && area_resp.response.clicked_elsewhere() {
        state.modals.dye_fav_menu = None;
        let click_pos = ui.input(|i| i.pointer.interact_pos());
        let popup_rect = ui.ctx().memory(|m| m.area_rect(popup_id));
        let outside_popup = match (click_pos, popup_rect) {
            (Some(p), Some(r)) => !r.contains(p),
            _ => true,
        };
        if outside_popup && btn_resp.clicked_elsewhere() {
            ui.memory_mut(|m| m.close_popup());
        }
    }
}

fn fav_menu_frame() -> Frame {
    theme::modal_frame()
        .corner_radius(CornerRadius::same(theme::radius::CARD))
        .inner_margin(Margin::same(theme::sp::L as i8))
}

fn active_body_font_size(ui: &egui::Ui) -> f32 {
    ui.style()
        .text_styles
        .get(&TextStyle::Body)
        .map(|f| f.size)
        .unwrap_or(super::DEFAULT_FONT_SIZE_PX)
}

fn dye_swatch_size_for(font_size_px: f32) -> f32 {
    (super::panel_font_size_px(font_size_px) * 1.8)
        .round()
        .clamp(21.0, 24.0)
}

fn draw_stain_trigger_button(
    ui: &mut egui::Ui,
    stain_id: u8,
    catalog: Option<&HousingCatalog>,
    lang: UiLanguage,
) -> egui::Response {
    let name = stain_display_name_cow(lang, stain_id, catalog);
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
    paint_swatch_box(painter, swatch_rect, stain_id, catalog, false);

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
        if stain_id == 0 {
            theme::GLASS_MUTED
        } else {
            theme::GLASS_TEXT
        },
    );
    attach_lazy_trigger_tooltip(resp, lang, stain_id, catalog)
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
    attach_lazy_trigger_tooltip(resp, lang, stain_id, catalog)
}

fn draw_dye_palette_contents(
    ui: &mut egui::Ui,
    catalog: Option<&HousingCatalog>,
    search: &mut String,
    favorite_stains: &[u8],
    view: &DyePaletteViewSpec,
) -> PaletteOutcome {
    let lang = view.lang;
    let mut outcome = PaletteOutcome::default();
    let clear_side = theme::control_h(ui);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = theme::sp::S;
        let search_w = (ui.available_width()
            - if search.is_empty() {
                0.0
            } else {
                clear_side + theme::sp::S
            })
        .max(120.0);
        ui.scope(|ui| {
            theme::apply_recessed_input_visuals(ui);
            ui.add(
                egui::TextEdit::singleline(search)
                    .hint_text(lang.t("dye.search_hint"))
                    .desired_width(search_w),
            );
        });
        if !search.is_empty()
            && theme::icon_btn(
                ui,
                IconKind::Close,
                ButtonTone::Ghost,
                true,
                lang.t("dye.clear_search"),
            )
            .clicked()
        {
            search.clear();
        }
    });
    ui.add_space(theme::sp::S);

    let no_color_name = stain_display_name_cow(lang, 0, catalog);
    if theme::icon_text_full_width_button(
        ui,
        view.current_stain == 0,
        IconKind::NoDye,
        no_color_name.as_ref(),
        theme::GLASS_MUTED,
        lang.t("dye.reset_no_dye_tip"),
    )
    .clicked()
    {
        outcome.picked = Some(0);
    }

    let Some(cat) = catalog else {
        ui.add_space(theme::sp::S);
        ui.colored_label(theme::GLASS_MUTED, lang.t("dye.loading_catalog"));
        return outcome;
    };

    theme::hairline(ui);
    let query_folded = fold_text(search);
    let groups = cached_dye_palette_groups(ui, cat, &query_folded, favorite_stains);
    let grid_ctx = SwatchGridCtx {
        current_stain: view.current_stain,
        favorite_stains,
        suppress_instant_tip: view.suppress_instant_tip,
        swatch_size: view.swatch_size,
        lang,
    };
    theme::VScroll::new("mp_dye_palette_scroll")
        .max_height(view.scroll_max_h)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            outcome.merge(draw_palette_scroll_body(ui, cat, &groups, &grid_ctx));
        });
    outcome
}

fn draw_palette_scroll_body(
    ui: &mut egui::Ui,
    cat: &HousingCatalog,
    groups: &DyePaletteGroups,
    grid_ctx: &SwatchGridCtx<'_>,
) -> PaletteOutcome {
    let mut outcome = PaletteOutcome::default();
    let mut any_shown = false;
    if !groups.favs.is_empty() {
        any_shown = true;
        draw_favorites_header(ui, groups.favs.len(), grid_ctx.lang);
        ui.add_space(theme::sp::XS);
        outcome.merge(draw_swatch_grid(ui, cat, &groups.favs, false, grid_ctx));
        theme::hairline(ui);
        ui.add_space(theme::sp::XS);
    }
    for (idx, &shade) in SHADE_ORDER.iter().enumerate() {
        let ids = &groups.shades[idx];
        if ids.is_empty() {
            continue;
        }
        any_shown = true;
        ui.label(
            RichText::new(shade_group_label_for(grid_ctx.lang, shade))
                .small()
                .color(theme::GLASS_MUTED),
        );
        ui.add_space(theme::sp::XS);
        outcome.merge(draw_swatch_grid(ui, cat, ids, true, grid_ctx));
    }
    if !groups.others.is_empty() {
        any_shown = true;
        ui.label(
            RichText::new(shade_group_label_for(grid_ctx.lang, 255))
                .small()
                .color(theme::GLASS_MUTED),
        );
        ui.add_space(theme::sp::XS);
        outcome.merge(draw_swatch_grid(ui, cat, &groups.others, true, grid_ctx));
    }
    if !any_shown {
        ui.colored_label(theme::GLASS_MUTED, grid_ctx.lang.t("dye.no_matches"));
    }
    outcome
}

fn draw_favorites_header(ui: &mut egui::Ui, count: usize, lang: UiLanguage) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = theme::sp::S;
        let icon_side = (active_body_font_size(ui) * 0.78).clamp(10.0, 14.0);
        let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(icon_side), egui::Sense::hover());
        paint_icon(ui.painter(), icon_rect, IconKind::Star, theme::GLASS_AMBER);
        let fav_lbl = lang.t("dye.favorites");
        ui.label(
            RichText::new(format!("{fav_lbl} ({count})"))
                .small()
                .color(theme::GLASS_AMBER),
        );
    });
}

const FNV1A_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV1A_PRIME: u64 = 0x0100_0000_01b3;

fn fnv1a_byte(h: &mut u64, b: u8) {
    *h ^= u64::from(b);
    *h = h.wrapping_mul(FNV1A_PRIME);
}

fn fnv1a_bytes(h: &mut u64, bytes: &[u8]) {
    for &b in bytes {
        fnv1a_byte(h, b);
    }
}

fn fnv1a_str(h: &mut u64, s: &str) {
    fnv1a_bytes(h, &(s.len() as u64).to_le_bytes());
    fnv1a_bytes(h, s.as_bytes());
}

fn stains_fingerprint(catalog: &HousingCatalog) -> u64 {
    let mut h = FNV1A_OFFSET_BASIS;
    fnv1a_bytes(&mut h, &(catalog.active_lang as u16).to_le_bytes());
    match catalog.alias_lang {
        Some(lang) => {
            fnv1a_byte(&mut h, 1);
            fnv1a_bytes(&mut h, &(lang as u16).to_le_bytes());
        }
        None => fnv1a_byte(&mut h, 0),
    }
    fnv1a_bytes(&mut h, &(catalog.stains.len() as u64).to_le_bytes());
    for stain in &catalog.stains {
        fnv1a_byte(&mut h, stain.id);
        fnv1a_byte(&mut h, stain.shade);
        fnv1a_byte(&mut h, u8::from(stain.is_housing_applicable));
        fnv1a_str(&mut h, &stain.name_folded);
        fnv1a_str(&mut h, &stain.alias_folded);
        fnv1a_str(&mut h, &stain.chosung);
    }
    h
}

fn favorites_hash(favorite_stains: &[u8]) -> u64 {
    let mut h = FNV1A_OFFSET_BASIS;
    fnv1a_bytes(&mut h, favorite_stains);
    fnv1a_bytes(&mut h, &(favorite_stains.len() as u64).to_le_bytes());
    h
}

fn cached_dye_palette_groups(
    ui: &mut egui::Ui,
    catalog: &HousingCatalog,
    query_folded: &str,
    favorite_stains: &[u8],
) -> Arc<DyePaletteGroups> {
    let cache_id = egui::Id::new("mp_dye_palette_groups_cache");
    let key = DyePaletteCacheKey {
        stains_hash: stains_fingerprint(catalog),
        catalog_len: catalog.stains.len(),
        query_folded: query_folded.to_owned(),
        favorites_hash: favorites_hash(favorite_stains),
    };
    if let Some(cached) = ui.data(|d| d.get_temp::<DyePaletteCache>(cache_id))
        && cached.key == key
    {
        return cached.groups;
    }

    let favs = favorite_stains
        .iter()
        .copied()
        .filter(|&id| id != 0)
        .filter(|&id| {
            catalog
                .stain_by_id(id)
                .is_some_and(|s| s.is_housing_applicable && stain_matches_query(s, query_folded))
        })
        .collect();
    let mut shades: [Vec<u8>; SHADE_ORDER.len()] = Default::default();
    let mut others = Vec::new();
    for stain in &catalog.stains {
        if stain.id == 0
            || !stain.is_housing_applicable
            || !stain_matches_query(stain, query_folded)
        {
            continue;
        }
        if let Some(pos) = SHADE_ORDER.iter().position(|&sh| sh == stain.shade) {
            shades[pos].push(stain.id);
        } else {
            others.push(stain.id);
        }
    }
    let groups = Arc::new(DyePaletteGroups {
        favs,
        shades,
        others,
    });
    ui.data_mut(|d| {
        d.insert_temp(
            cache_id,
            DyePaletteCache {
                key,
                groups: Arc::clone(&groups),
            },
        );
    });
    groups
}

fn stain_matches_query(stain: &StainEntry, query_folded: &str) -> bool {
    if query_folded.is_empty() {
        return true;
    }
    let mut id_buf = [0u8; 3];
    let id_str = theme::format_u8_ascii(stain.id, &mut id_buf);
    matches_folded_query(
        &stain.name_folded,
        &stain.alias_folded,
        &stain.chosung,
        id_str,
        query_folded,
    )
}

#[cfg(test)]
pub(crate) fn collect_favorite_entries_with<'a>(
    favorite_stains: &[u8],
    query_folded: &str,
    lookup: impl Fn(u8) -> Option<&'a StainEntry>,
) -> Vec<&'a StainEntry> {
    favorite_stains
        .iter()
        .filter(|&&id| id != 0)
        .filter_map(|&id| lookup(id))
        .filter(|s| s.is_housing_applicable && stain_matches_query(s, query_folded))
        .collect()
}

fn draw_swatch_grid(
    ui: &mut egui::Ui,
    catalog: &HousingCatalog,
    stain_ids: &[u8],
    show_fav_pip: bool,
    grid: &SwatchGridCtx<'_>,
) -> PaletteOutcome {
    let mut outcome = PaletteOutcome::default();
    let swatch_size = grid.swatch_size;
    for chunk in stain_ids.chunks(SWATCH_COLS) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(theme::sp::S);
            for &stain_id in chunk {
                let Some(stain) = catalog.stain_by_id(stain_id) else {
                    continue;
                };
                let selected = stain.id == grid.current_stain;
                let is_fav = grid.favorite_stains.contains(&stain.id);
                let (rect, resp) =
                    ui.allocate_exact_size(Vec2::splat(swatch_size), egui::Sense::click());
                paint_entry_swatch(
                    ui.painter(),
                    rect,
                    stain,
                    selected || resp.hovered(),
                    show_fav_pip && is_fav,
                );
                if resp.hovered() && !grid.suppress_instant_tip {
                    show_instant_stain_tooltip(ui, stain, is_fav, grid.lang);
                }
                if resp.clicked() {
                    outcome.picked = Some(stain.id);
                } else if resp.secondary_clicked() {
                    let pos = ui
                        .input(|i| i.pointer.interact_pos())
                        .unwrap_or_else(|| rect.right_top());
                    outcome.right_clicked = Some((stain.id, pos));
                }
            }
        });
        ui.add_space(theme::sp::XS);
    }
    ui.add_space(theme::sp::S);
    outcome
}

fn show_instant_stain_tooltip(ui: &egui::Ui, stain: &StainEntry, is_fav: bool, lang: UiLanguage) {
    let tip_id = egui::Id::new("mp_dye_instant_tip");
    egui::show_tooltip_at_pointer(ui.ctx(), ui.layer_id(), tip_id, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = theme::sp::M;
            let (preview_rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), egui::Sense::hover());
            paint_entry_swatch(ui.painter(), preview_rect, stain, false, false);
            ui.label(RichText::new(&stain.name).strong().color(theme::GLASS_TEXT));
            ui.label(
                RichText::new(format!("(#{})", stain.id))
                    .small()
                    .color(theme::GLASS_MUTED),
            );
            if is_fav {
                let (star_rect, _) =
                    ui.allocate_exact_size(Vec2::splat(13.0), egui::Sense::hover());
                paint_icon(ui.painter(), star_rect, IconKind::Star, theme::GLASS_AMBER);
            }
        });
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = theme::sp::S;
            if !is_fav {
                let (star_rect, _) =
                    ui.allocate_exact_size(Vec2::splat(11.0), egui::Sense::hover());
                paint_icon(
                    ui.painter(),
                    star_rect,
                    IconKind::StarOutline,
                    theme::GLASS_MUTED,
                );
            }
            ui.label(
                RichText::new(lang.t("dye.right_click_favorite"))
                    .small()
                    .color(theme::GLASS_MUTED),
            );
        });
    });
}

fn paint_swatch_box(
    painter: &egui::Painter,
    rect: Rect,
    stain_id: u8,
    catalog: Option<&HousingCatalog>,
    highlighted: bool,
) {
    let cr = CornerRadius::same(theme::radius::CTRL);
    let color = stain_color32(stain_id, catalog);
    painter.rect_filled(rect, cr, color);
    if stain_id == 0 {
        let inset = (rect.width().min(rect.height()) * 0.18).max(2.0);
        painter.line_segment(
            [
                Pos2::new(rect.left() + inset, rect.bottom() - inset),
                Pos2::new(rect.right() - inset, rect.top() + inset),
            ],
            Stroke::new(1.5, theme::GLASS_DANGER.gamma_multiply(0.85)),
        );
    }
    let stroke = if highlighted {
        Stroke::new(1.8, theme::GLASS_ACCENT)
    } else {
        Stroke::new(1.0, theme::GLASS_HAIRLINE)
    };
    painter.rect_stroke(rect, cr, stroke, egui::StrokeKind::Inside);
}

fn paint_entry_swatch(
    painter: &egui::Painter,
    rect: Rect,
    stain: &StainEntry,
    highlighted: bool,
    show_fav_pip: bool,
) {
    let cr = CornerRadius::same(theme::radius::CTRL);
    let color = Color32::from_rgb(stain.srgb[0], stain.srgb[1], stain.srgb[2]);
    painter.rect_filled(rect, cr, color);
    if stain.is_metallic {
        let sheen_a = Pos2::new(rect.left() + 3.0, rect.top() + 3.0);
        let sheen_b = Pos2::new(rect.center().x + 2.0, rect.top() + 3.0);
        painter.line_segment(
            [sheen_a, sheen_b],
            Stroke::new(2.0, Color32::WHITE.gamma_multiply(0.55)),
        );
    }
    if show_fav_pip {
        let pip_r = (rect.width() * 0.13).clamp(2.2, 3.4);
        let pip_center = Pos2::new(rect.right() - pip_r - 2.0, rect.top() + pip_r + 2.0);
        painter.circle_filled(pip_center, pip_r + 1.0, theme::GLASS_OVERLAY_BG);
        painter.circle_filled(pip_center, pip_r, theme::GLASS_AMBER);
    }
    let stroke = if highlighted {
        Stroke::new(2.0, theme::GLASS_ACCENT)
    } else {
        Stroke::new(1.0, theme::GLASS_HAIRLINE)
    };
    painter.rect_stroke(rect, cr, stroke, egui::StrokeKind::Inside);
}
