use egui::{Align2, Color32, CornerRadius, Frame, Margin, Pos2, Rect, Stroke, Vec2};

use crate::catalog::types::CatalogRole;
use crate::housing_scene::ids::ZoneScope;
use crate::i18n::{UiLanguage, role_label};
use mirage_housing::editor::modes::WorkspaceMode;

use super::super::icons::{IconKind, role_icon_kind};
use super::super::theme;
use super::super::{
    BottomDockTab, EditorUiCommand, EditorUiContext, EditorUiState, GLASS_AMBER, GLASS_BORDER,
    GLASS_MUTED, GLASS_TEXT, LeftDrawerTab, RightDockTab, WorkspaceCmd, top_bar,
};
#[cfg(test)]
use super::UtilityStripButtons;
use super::{HUD_BOTTOM_MARGIN, HUD_EDGE_MARGIN};

const RAIL_BTN_SIDE: f32 = 28.0;
const STRIP_BTN_SIDE: f32 = 28.0;

pub(super) fn draw_top_left_pill(
    ctx: &egui::Context,
    screen: Rect,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    max_outer_w: f32,
    commands: &mut Vec<EditorUiCommand>,
) -> Rect {
    let frame = hud_pill_frame(state.prefs.panel_opacity);
    let pad_x = frame.total_margin().sum().x;
    let max_inner_w = (max_outer_w - pad_x).max(240.0);
    let pos = Pos2::new(
        screen.left() + HUD_EDGE_MARGIN,
        screen.top() + HUD_EDGE_MARGIN,
    );
    let resp = egui::Area::new(egui::Id::new("mp_hud_top_left_pill"))
        .fixed_pos(pos)
        .constrain(false)
        .interactable(true)
        .show(ctx, |ui| {
            frame.show(ui, |ui| {
                ui.set_max_width(max_inner_w);
                top_bar::draw_floating_top_left_bar(ui, state, data, max_inner_w, commands);
            });
        });
    // Popups opened from the pill anchor below its outer edge (read back next frame).
    ctx.data_mut(|d| d.insert_temp(top_bar::top_left_pill_rect_id(), resp.response.rect));
    resp.response.rect
}

pub(super) fn draw_category_launcher_rail(
    ctx: &egui::Context,
    screen: Rect,
    state: &mut EditorUiState,
    scope: ZoneScope,
) -> Rect {
    let lang = state.prefs.ui_lang;
    let catalog_open =
        state.dock.bottom_dock_open && state.dock.bottom_tab == BottomDockTab::Catalog;
    let designs_open =
        state.dock.bottom_dock_open && state.dock.bottom_tab == BottomDockTab::Designs;
    let presets_open =
        state.dock.bottom_dock_open && state.dock.bottom_tab == BottomDockTab::Presets;
    let roles = CatalogRole::for_scope(scope);
    let effective_role = state.catalog.role.filter(|r| r.scope() == scope);
    let btn_size = Vec2::splat(RAIL_BTN_SIDE);
    let frame = hud_rail_frame(state.prefs.panel_opacity);
    let pad_y = frame.total_margin().sum().y;
    let spacing_y = 2.0;
    let item_count = (roles.len() + 4) as f32;
    let rail_h = item_count * RAIL_BTN_SIDE + 7.0 + item_count * spacing_y + pad_y;
    let pos = Pos2::new(
        screen.left() + HUD_EDGE_MARGIN,
        (screen.bottom() - HUD_BOTTOM_MARGIN - rail_h).max(screen.top() + HUD_EDGE_MARGIN),
    );

    let resp = egui::Area::new(egui::Id::new("mp_hud_category_rail"))
        .fixed_pos(pos)
        .constrain(false)
        .interactable(true)
        .show(ctx, |ui| {
            frame.show(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::new(0.0, spacing_y);
                let search_active =
                    catalog_open && !state.catalog.favorites_only && effective_role.is_none();
                if theme::selectable_icon_button(
                    ui,
                    search_active,
                    IconKind::Search,
                    btn_size,
                    GLASS_TEXT,
                    &state.prefs.keybinds.hint_suffix(
                        crate::keybinds::ShortcutAction::FocusCatalogSearch,
                        lang.t("hud.rail.search_catalog"),
                    ),
                )
                .clicked()
                {
                    state.focus_catalog_search();
                }

                let fav_active = catalog_open && state.catalog.favorites_only;
                let fav_color = if fav_active { GLASS_AMBER } else { GLASS_MUTED };
                if theme::selectable_icon_button(
                    ui,
                    fav_active,
                    IconKind::Star,
                    btn_size,
                    fav_color,
                    lang.t("hud.rail.favorites"),
                )
                .clicked()
                {
                    state.toggle_catalog_favorites();
                }

                if theme::selectable_icon_button(
                    ui,
                    designs_open,
                    IconKind::Designs,
                    btn_size,
                    GLASS_TEXT,
                    lang.t("hud.rail.designs"),
                )
                .clicked()
                {
                    state.toggle_bottom_tab(BottomDockTab::Designs);
                }

                if theme::selectable_icon_button(
                    ui,
                    presets_open,
                    IconKind::Presets,
                    btn_size,
                    GLASS_TEXT,
                    &state.prefs.keybinds.hint_suffix(
                        crate::keybinds::ShortcutAction::TogglePresetsDrawer,
                        lang.t("hud.utility.presets_tip"),
                    ),
                )
                .clicked()
                {
                    state.toggle_bottom_tab(BottomDockTab::Presets);
                }

                draw_rail_divider(ui, RAIL_BTN_SIDE);

                for &role in roles {
                    let active = catalog_open
                        && !state.catalog.favorites_only
                        && effective_role == Some(role);
                    if theme::selectable_icon_button(
                        ui,
                        active,
                        role_icon_kind(role),
                        btn_size,
                        GLASS_TEXT,
                        role_label(lang, role),
                    )
                    .clicked()
                    {
                        state.toggle_catalog_role(role);
                    }
                }
            });
        });
    resp.response.rect
}

#[cfg(test)]
pub(super) type UtilityStripReturn = (Rect, UtilityStripButtons);
#[cfg(not(test))]
pub(super) type UtilityStripReturn = Rect;

pub(super) fn draw_utility_strip(
    ctx: &egui::Context,
    screen: Rect,
    state: &mut EditorUiState,
    active_right_tab: RightDockTab,
    has_debug: bool,
    commands: &mut Vec<EditorUiCommand>,
) -> UtilityStripReturn {
    let spacing_x = 3.0;
    let divider_w = 7.0;
    let btn_count = if has_debug { 8 } else { 7 };
    let divider_count = 2usize;
    let inner_w = btn_count as f32 * STRIP_BTN_SIDE
        + divider_count as f32 * divider_w
        + (btn_count + divider_count - 1) as f32 * spacing_x;
    let frame = hud_utility_bar_frame(state.prefs.panel_opacity);
    let pad_x = frame.total_margin().sum().x;
    let strip_w = inner_w + pad_x;
    let pos = Pos2::new(
        screen.right() - HUD_EDGE_MARGIN - strip_w,
        screen.top() + HUD_EDGE_MARGIN,
    );
    #[cfg(test)]
    let mut buttons = UtilityStripButtons::default();
    let resp = egui::Area::new(egui::Id::new("mp_hud_utility_strip"))
        .fixed_pos(pos)
        .constrain(false)
        .interactable(true)
        .show(ctx, |ui| {
            frame.show(ui, |ui| {
                ui.allocate_ui_with_layout(
                    Vec2::new(inner_w, STRIP_BTN_SIDE),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(spacing_x, 0.0);
                        let (r_out, r_atmo, r_dbg) =
                            draw_utility_right_group(ui, state, active_right_tab, has_debug);
                        draw_strip_vertical_divider(ui, STRIP_BTN_SIDE);
                        let (r_fix, r_pre) = draw_utility_bottom_group(ui, state);
                        draw_strip_vertical_divider(ui, STRIP_BTN_SIDE);
                        let (r_hide, r_gear) = draw_utility_app_group(ui, state, commands);
                        #[cfg(test)]
                        {
                            buttons = UtilityStripButtons {
                                outliner: r_out,
                                atmosphere: r_atmo,
                                debug: r_dbg,
                                fixtures: r_fix,
                                presets: r_pre,
                                hud_hide: r_hide,
                                settings: r_gear,
                            };
                        }
                        #[cfg(not(test))]
                        let _ = (r_out, r_atmo, r_dbg, r_fix, r_pre, r_hide, r_gear);
                    },
                );
            });
        });
    #[cfg(test)]
    {
        (resp.response.rect, buttons)
    }
    #[cfg(not(test))]
    {
        resp.response.rect
    }
}

fn draw_utility_right_group(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    active_right_tab: RightDockTab,
    has_debug: bool,
) -> (Rect, Rect, Option<Rect>) {
    let lang = state.prefs.ui_lang;
    let btn_size = Vec2::splat(STRIP_BTN_SIDE);
    let outliner_active = state.dock.right_dock_open && active_right_tab == RightDockTab::Scene;
    let out_resp = theme::selectable_icon_button(
        ui,
        outliner_active,
        IconKind::Outliner,
        btn_size,
        GLASS_TEXT,
        &state.prefs.keybinds.hint_suffix(
            crate::keybinds::ShortcutAction::ToggleOutlinerDrawer,
            lang.t("hud.outliner"),
        ),
    );
    if out_resp.clicked() {
        state.toggle_right_tab(RightDockTab::Scene);
    }

    let atmo_active = state.dock.right_dock_open && active_right_tab == RightDockTab::Atmosphere;
    let atmo_resp = theme::selectable_icon_button(
        ui,
        atmo_active,
        IconKind::Sun,
        btn_size,
        if atmo_active { GLASS_AMBER } else { GLASS_TEXT },
        &state.prefs.keybinds.hint_suffix(
            crate::keybinds::ShortcutAction::ToggleRenderDrawer,
            lang.t("hud.utility.atmosphere_tip"),
        ),
    );
    if atmo_resp.clicked() {
        state.toggle_right_tab(RightDockTab::Atmosphere);
    }

    let dbg_rect = if has_debug {
        let dbg_active =
            state.dock.right_dock_open && active_right_tab == RightDockTab::DebugCompare;
        let dbg_resp = draw_debug_compare_strip_button(ui, dbg_active, btn_size, lang);
        if dbg_resp.clicked() {
            state.toggle_tab(LeftDrawerTab::DebugCompare);
        }
        Some(dbg_resp.rect)
    } else {
        None
    };
    (out_resp.rect, atmo_resp.rect, dbg_rect)
}

fn draw_utility_bottom_group(ui: &mut egui::Ui, state: &mut EditorUiState) -> (Rect, Rect) {
    let lang = state.prefs.ui_lang;
    let btn_size = Vec2::splat(STRIP_BTN_SIDE);
    let fixtures_active =
        state.dock.bottom_dock_open && state.dock.bottom_tab == BottomDockTab::Fixtures;
    let fix_resp = theme::selectable_icon_button(
        ui,
        fixtures_active,
        IconKind::Fixtures,
        btn_size,
        GLASS_TEXT,
        &state.prefs.keybinds.hint_suffix(
            crate::keybinds::ShortcutAction::ToggleFixturesDrawer,
            lang.t("hud.fixtures_renovation"),
        ),
    );
    if fix_resp.clicked() {
        state.toggle_bottom_tab(BottomDockTab::Fixtures);
    }

    let presets_active =
        state.dock.bottom_dock_open && state.dock.bottom_tab == BottomDockTab::Presets;
    let pre_resp = theme::selectable_icon_button(
        ui,
        presets_active,
        IconKind::Presets,
        btn_size,
        GLASS_TEXT,
        &state.prefs.keybinds.hint_suffix(
            crate::keybinds::ShortcutAction::TogglePresetsDrawer,
            lang.t("hud.utility.presets_tip"),
        ),
    );
    if pre_resp.clicked() {
        state.toggle_bottom_tab(BottomDockTab::Presets);
    }
    (fix_resp.rect, pre_resp.rect)
}

fn draw_utility_app_group(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    commands: &mut Vec<EditorUiCommand>,
) -> (Rect, Rect) {
    let lang = state.prefs.ui_lang;
    let btn_size = Vec2::splat(STRIP_BTN_SIDE);
    let kb = &state.prefs.keybinds;
    let help_resp = theme::selectable_icon_button(
        ui,
        state.modals.controls_sheet_open,
        IconKind::Info,
        btn_size,
        GLASS_TEXT,
        &kb.hint_suffix(
            crate::keybinds::ShortcutAction::ShowControls,
            lang.t("hud.utility.controls_tip"),
        ),
    );
    if help_resp.clicked() {
        state.modals.controls_sheet_open = !state.modals.controls_sheet_open;
    }

    let ui_key = kb.label(crate::keybinds::ShortcutAction::ToggleUiMode);
    let hide_tip = if ui_key.is_empty() {
        lang.t("hud.utility.hide_hud_tip").to_owned()
    } else {
        lang.tf("hud.utility.hide_hud_tip_key", &[("key", &ui_key)])
    };
    let hide_resp = theme::selectable_icon_button(
        ui,
        false,
        IconKind::HudHide,
        btn_size,
        GLASS_TEXT,
        &hide_tip,
    );
    if hide_resp.clicked() {
        commands.push(WorkspaceCmd::SetWorkspaceMode(WorkspaceMode::View).into());
    }

    let gear_resp = theme::selectable_icon_button(
        ui,
        state.modals.options_modal_open,
        IconKind::Gear,
        btn_size,
        GLASS_TEXT,
        &kb.hint_suffix(
            crate::keybinds::ShortcutAction::OpenSettings,
            lang.t("hud.utility.settings_tip"),
        ),
    );
    if gear_resp.clicked() {
        state.modals.options_modal_open = !state.modals.options_modal_open;
    }
    (hide_resp.rect, gear_resp.rect)
}

fn draw_debug_compare_strip_button(
    ui: &mut egui::Ui,
    active: bool,
    size: Vec2,
    lang: UiLanguage,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let pressed = resp.is_pointer_button_down_on();
    let bg = if active {
        if resp.hovered() {
            theme::GLASS_ACCENT_TINT_HOVER
        } else {
            theme::GLASS_ACCENT_TINT
        }
    } else if pressed {
        theme::GLASS_FILL_PRESSED
    } else if resp.hovered() {
        theme::GLASS_FILL_HOVER
    } else {
        Color32::TRANSPARENT
    };
    let painter = ui.painter();
    if bg != Color32::TRANSPARENT {
        painter.rect_filled(rect, CornerRadius::same(theme::radius::CTRL), bg);
    }
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        "A/B",
        egui::FontId::proportional(10.5),
        if active { GLASS_AMBER } else { GLASS_MUTED },
    );
    resp.on_hover_text(lang.t("hud.utility.debug_compare_tip"))
}

fn draw_rail_divider(ui: &mut egui::Ui, width: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 7.0), egui::Sense::hover());
    ui.painter().line_segment(
        [
            Pos2::new(rect.left() + 4.0, rect.center().y),
            Pos2::new(rect.right() - 4.0, rect.center().y),
        ],
        Stroke::new(1.0, GLASS_BORDER),
    );
}

fn draw_strip_vertical_divider(ui: &mut egui::Ui, height: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(7.0, height), egui::Sense::hover());
    ui.painter().line_segment(
        [
            Pos2::new(rect.center().x, rect.top() + 4.0),
            Pos2::new(rect.center().x, rect.bottom() - 4.0),
        ],
        Stroke::new(1.0, GLASS_BORDER),
    );
}

fn hud_pill_frame(opacity: f32) -> Frame {
    theme::shell_frame_with_opacity(opacity).inner_margin(Margin::symmetric(theme::sp::L as i8, 5))
}

fn hud_utility_bar_frame(opacity: f32) -> Frame {
    theme::shell_frame_with_opacity(opacity).inner_margin(Margin::symmetric(theme::sp::M as i8, 5))
}

fn hud_rail_frame(opacity: f32) -> Frame {
    theme::shell_frame_with_opacity(opacity).inner_margin(Margin::symmetric(theme::sp::M as i8, 5))
}
