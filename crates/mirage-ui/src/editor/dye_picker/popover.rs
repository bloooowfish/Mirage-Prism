use egui::{Align2, CornerRadius, Frame, Margin, Pos2, RichText, Vec2};

use super::super::icons::IconKind;
use super::super::picker_flyout::{
    compute_bottom_overlay_flyout_placement, compute_inspector_left_placement,
    draw_picker_flyout_header,
};
use super::super::theme;
use super::super::{DyeFavMenuState, EditorUiState};
use super::palette::{
    DyePaletteViewSpec, SWATCH_COLS, SWATCH_TO_SCROLL_GAP, draw_dye_palette_contents,
    paint_swatch_box,
};
use super::{
    DyePickerEnv, DyeSearchSlot, active_body_font_size, dye_swatch_size_for, stain_display_name_for,
};

#[derive(Clone, Copy)]
pub(super) struct StainPopoverSpec<'a> {
    pub id_salt: &'a str,
    pub current_stain: u8,
    pub search_slot: DyeSearchSlot,
    /// Right-click on the trigger clears to "No Dye". Off for batch editing,
    /// where a stray right-click would silently strip every selected item.
    pub clear_on_secondary_click: bool,
}

struct DyePopoverPlacement {
    pos: Pos2,
    pivot: Align2,
    popup_w: f32,
    swatch_size: f32,
    scroll_max_h: f32,
}

struct FavMenuCtx<'a> {
    id_salt: &'a str,
    popup_id: egui::Id,
    just_opened: bool,
}

fn is_fav_menu_for(menu: &Option<DyeFavMenuState>, id_salt: &str) -> bool {
    menu.as_ref().is_some_and(|m| m.popup_salt == id_salt)
}

fn clear_stale_fav_menu(menu: &mut Option<DyeFavMenuState>, id_salt: &str) {
    if is_fav_menu_for(menu, id_salt) {
        *menu = None;
    }
}

fn search_text_for_slot(state: &mut EditorUiState, slot: DyeSearchSlot) -> &mut String {
    match slot {
        DyeSearchSlot::Inspector => &mut state.inspector.dye_search,
        DyeSearchSlot::FixtureWindow => &mut state.fixtures.window_stain_search,
        DyeSearchSlot::FixtureDoor => &mut state.fixtures.door_stain_search,
        DyeSearchSlot::FixtureExterior(kind) => state.fixtures.exterior_stain_search_mut(kind),
    }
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

    let (pos, pivot, scroll_max_h) = if search_slot == DyeSearchSlot::Inspector {
        compute_inspector_left_placement(ui, btn_resp.rect, outer_w)
    } else {
        compute_bottom_overlay_flyout_placement(ui, btn_resp.rect, outer_w)
    };
    DyePopoverPlacement {
        pos,
        pivot,
        popup_w,
        swatch_size,
        scroll_max_h,
    }
}

pub(super) fn handle_stain_popover(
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
        clear_on_secondary_click,
    } = spec;
    let lang = state.prefs.ui_lang;
    let popup_id = ui.make_persistent_id(id_salt);
    let was_open = ui.memory(|m| m.is_popup_open(popup_id));

    if clear_on_secondary_click && btn_resp.secondary_clicked() {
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
                    super::super::apply_panel_compact_style(ui.style_mut(), font_size_px);
                    ui.set_width(placement.popup_w);
                    ui.set_min_width(placement.popup_w);
                    ui.set_max_width(placement.popup_w);
                    if draw_picker_flyout_header(ui, lang.t("inspector.dye"), lang) {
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
            FavMenuCtx {
                id_salt,
                popup_id,
                just_opened: just_opened_fav_menu,
            },
            btn_resp,
            state,
            env,
        );
    }

    picked
}

fn draw_dye_fav_context_menu(
    ui: &mut egui::Ui,
    ctx: FavMenuCtx<'_>,
    btn_resp: &egui::Response,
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

    let area_resp = egui::Area::new(egui::Id::new(("mp_dye_fav_menu", ctx.id_salt)))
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

    if !ctx.just_opened && area_resp.response.clicked_elsewhere() {
        state.modals.dye_fav_menu = None;
        let click_pos = ui.input(|i| i.pointer.interact_pos());
        let popup_rect = ui.ctx().memory(|m| m.area_rect(ctx.popup_id));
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
