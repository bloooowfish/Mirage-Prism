use std::borrow::Cow;
use std::sync::Arc;

use egui::{
    Color32, CornerRadius, FontId, Frame, Margin, PopupCloseBehavior, Pos2, Rect, RichText, Stroke,
    TextStyle, Vec2,
};

use crate::catalog::HousingCatalog;
use crate::catalog::search::fold_text;
use crate::catalog::types::StainEntry;
use crate::i18n::{UiLanguage, shade_group_label as i18n_shade_group_label};
use crate::scene::ids::ExteriorFixtureKind;

use super::icons::{IconKind, icon_text_full_width_button, paint_icon};
use super::theme::{self, ButtonTone};
use super::{DyeFavMenuState, EditorUiState, matches_folded_query};

const SHADE_ORDER: [u8; 8] = [2, 4, 5, 6, 7, 8, 9, 10];
const SWATCH_COLS: usize = 8;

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
    lang: UiLanguage,
}

#[derive(Clone, PartialEq, Eq)]
struct DyePaletteCacheKey {
    stains_ptr: usize,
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
        if let Some(entry) = catalog.and_then(|c| c.stain_by_id(0)) {
            return Cow::Borrowed(&entry.name);
        }
        return Cow::Borrowed(lang.pick("염색 없음", "No Dye", "染色なし"));
    }
    if let Some(entry) = catalog.and_then(|c| c.stain_by_id(stain_id)) {
        return Cow::Borrowed(&entry.name);
    }
    let fallback = lang.pick("염료", "Dye", "カララント");
    Cow::Owned(format!("{fallback} #{stain_id}"))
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
        let hint = lang.pick(
            "좌클릭: 염색 선택 · 우클릭: 염색 해제",
            "Left-click: Pick dye · Right-click: Clear dye",
            "左クリック: 染色選択 · 右クリック: 染色解除",
        );
        format!("{name} (#{stain_id}) — {hint}")
    } else {
        let hint = lang.pick(
            "좌클릭: 염색 선택",
            "Left-click: Pick dye",
            "左クリック: 染色選択",
        );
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
    let lang = state.ui_lang;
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
    let lang = state.ui_lang;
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
    let lang = state.ui_lang;
    let popup_id = ui.make_persistent_id(id_salt);

    if btn_resp.secondary_clicked() {
        if ui.memory(|m| m.is_popup_open(popup_id)) {
            ui.memory_mut(|m| m.close_popup());
        }
        state.dye_fav_menu = None;
        return Some(0);
    }

    if btn_resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(popup_id));
    }

    if !ui.memory(|m| m.is_popup_open(popup_id)) {
        clear_stale_fav_menu(&mut state.dye_fav_menu, id_salt);
        return None;
    }

    let mut fav_menu_open = is_fav_menu_for(&state.dye_fav_menu, id_salt);
    if fav_menu_open && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        state.dye_fav_menu = None;
        fav_menu_open = false;
    }

    let close_behavior = if fav_menu_open {
        PopupCloseBehavior::IgnoreClicks
    } else {
        PopupCloseBehavior::CloseOnClickOutside
    };

    let swatch_size = dye_swatch_size(ui);
    let popup_w = (SWATCH_COLS as f32 * (swatch_size + theme::sp::S) + 26.0).max(216.0);
    let mut picked = None;
    let mut just_opened_fav_menu = false;

    egui::popup_below_widget(ui, popup_id, btn_resp, close_behavior, |ui| {
        ui.set_min_width(popup_w);
        ui.set_max_width(popup_w + 16.0);
        let suppress_instant_tip = state.dye_fav_menu.is_some();
        let search = match search_slot {
            DyeSearchSlot::Inspector => &mut state.inspector.dye_search,
            DyeSearchSlot::FixtureWindow => &mut state.fixtures.window_stain_search,
            DyeSearchSlot::FixtureDoor => &mut state.fixtures.door_stain_search,
            DyeSearchSlot::FixtureExterior(kind) => state.fixtures.exterior_stain_search_mut(kind),
        };
        let outcome = draw_dye_palette_contents(
            ui,
            current_stain,
            env.catalog,
            search,
            &state.favorite_stains,
            suppress_instant_tip,
            lang,
        );
        if let Some(new_stain) = outcome.picked {
            picked = Some(new_stain);
            state.dye_fav_menu = None;
            ui.memory_mut(|m| m.close_popup());
        } else if let Some((stain_id, pos)) = outcome.right_clicked {
            state.dye_fav_menu = Some(DyeFavMenuState {
                popup_salt: id_salt.to_owned(),
                stain_id,
                pos,
            });
            just_opened_fav_menu = true;
        }
    });

    if !ui.memory(|m| m.is_popup_open(popup_id)) {
        clear_stale_fav_menu(&mut state.dye_fav_menu, id_salt);
        return picked;
    }

    if is_fav_menu_for(&state.dye_fav_menu, id_salt) {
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
    let Some(menu) = state.dye_fav_menu.clone() else {
        return;
    };
    let lang = state.ui_lang;
    let is_fav = state.favorite_stains.contains(&menu.stain_id);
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
                        lang.pick("즐겨찾기에서 제거", "Remove Favorite", "お気に入り解除"),
                        theme::GLASS_MUTED,
                    )
                } else {
                    (
                        IconKind::Star,
                        lang.pick("즐겨찾기에 추가", "Add to Favorites", "お気に入り追加"),
                        theme::GLASS_AMBER,
                    )
                };
                if icon_text_full_width_button(ui, false, icon, label, color, "").clicked() {
                    toggled = true;
                }
            });
        });

    if toggled {
        state.toggle_favorite_stain(menu.stain_id);
        state.dye_fav_menu = None;
        return;
    }

    if !just_opened && area_resp.response.clicked_elsewhere() {
        state.dye_fav_menu = None;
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

fn dye_swatch_size(ui: &egui::Ui) -> f32 {
    (active_body_font_size(ui) * 1.5).round().clamp(18.0, 24.0)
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

    let bg = if resp.hovered() {
        theme::GLASS_BTN_HOVER
    } else {
        theme::GLASS_BTN_BG
    };
    let border = if resp.hovered() {
        theme::GLASS_ACCENT
    } else {
        theme::GLASS_BTN_STROKE
    };
    let cr = CornerRadius::same(theme::radius::CTRL);
    painter.rect_filled(rect, cr, bg);
    painter.rect_stroke(rect, cr, Stroke::new(1.0, border), egui::StrokeKind::Inside);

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
    current_stain: u8,
    catalog: Option<&HousingCatalog>,
    search: &mut String,
    favorite_stains: &[u8],
    suppress_instant_tip: bool,
    lang: UiLanguage,
) -> PaletteOutcome {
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
                    .hint_text(lang.pick(
                        "염료 검색 (한글/영문/초성)",
                        "Search dyes...",
                        "カララントを検索...",
                    ))
                    .desired_width(search_w),
            );
        });
        if !search.is_empty()
            && theme::icon_btn(
                ui,
                IconKind::Close,
                ButtonTone::Ghost,
                true,
                lang.pick("검색어 지우기", "Clear search", "検索をクリア"),
            )
            .clicked()
        {
            search.clear();
        }
    });
    ui.add_space(theme::sp::S);

    let no_color_name = stain_display_name_cow(lang, 0, catalog);
    if icon_text_full_width_button(
        ui,
        current_stain == 0,
        IconKind::NoDye,
        &format!("{no_color_name} (0)"),
        theme::GLASS_MUTED,
        lang.pick("염색 없음으로 초기화", "Reset to no dye", "染色なしに戻す"),
    )
    .clicked()
    {
        outcome.picked = Some(0);
        return outcome;
    }

    let Some(cat) = catalog else {
        ui.add_space(theme::sp::S);
        ui.colored_label(
            theme::GLASS_MUTED,
            lang.pick(
                "카탈로그 로딩 중...",
                "Loading catalog...",
                "カタログ読込中...",
            ),
        );
        return outcome;
    };

    theme::hairline(ui);
    let query_folded = fold_text(search);
    let groups = cached_dye_palette_groups(ui, cat, &query_folded, favorite_stains);
    let grid_ctx = SwatchGridCtx {
        current_stain,
        favorite_stains,
        suppress_instant_tip,
        lang,
    };
    egui::ScrollArea::vertical()
        .id_salt("mp_dye_palette_scroll")
        .max_height(300.0)
        .show(ui, |ui| {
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
        ui.colored_label(
            theme::GLASS_MUTED,
            grid_ctx.lang.pick(
                "일치하는 염료가 없습니다.",
                "No matching dyes found.",
                "一致するカララントがありません。",
            ),
        );
    }
    outcome
}

fn draw_favorites_header(ui: &mut egui::Ui, count: usize, lang: UiLanguage) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = theme::sp::S;
        let icon_side = (active_body_font_size(ui) * 0.78).clamp(10.0, 14.0);
        let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(icon_side), egui::Sense::hover());
        paint_icon(ui.painter(), icon_rect, IconKind::Star, theme::GLASS_AMBER);
        let fav_lbl = lang.pick("즐겨찾기", "Favorites", "お気に入り");
        ui.label(
            RichText::new(format!("{fav_lbl} ({count})"))
                .small()
                .color(theme::GLASS_AMBER),
        );
    });
}

fn favorites_hash(favorite_stains: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in favorite_stains {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h ^= favorite_stains.len() as u64;
    h.wrapping_mul(0x0100_0000_01b3)
}

fn cached_dye_palette_groups(
    ui: &mut egui::Ui,
    catalog: &HousingCatalog,
    query_folded: &str,
    favorite_stains: &[u8],
) -> Arc<DyePaletteGroups> {
    let cache_id = egui::Id::new("mp_dye_palette_groups_cache");
    let key = DyePaletteCacheKey {
        stains_ptr: catalog.stains.as_ptr() as usize,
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

fn format_u8_ascii(mut n: u8, buf: &mut [u8; 3]) -> &str {
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (n % 10);
        n /= 10;
        if n == 0 {
            break;
        }
    }
    std::str::from_utf8(&buf[i..]).unwrap_or("")
}

fn stain_matches_query(stain: &StainEntry, query_folded: &str) -> bool {
    if query_folded.is_empty() {
        return true;
    }
    let mut id_buf = [0u8; 3];
    let id_str = format_u8_ascii(stain.id, &mut id_buf);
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
    let swatch_size = dye_swatch_size(ui);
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
                RichText::new(lang.pick(
                    "우클릭: 즐겨찾기",
                    "Right-click: Favorite",
                    "右クリック: お気に入り",
                ))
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
        Stroke::new(1.0, theme::GLASS_BTN_STROKE)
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
