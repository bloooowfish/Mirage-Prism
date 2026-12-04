use egui::{Align2, Color32, CornerRadius, Frame, Pos2, Rect, RichText, Stroke, Vec2};

use crate::housing_scene::ids::ZoneScope;
use crate::i18n::{UiLanguage, role_label};

use super::super::theme;
use super::super::{
    BottomDockTab, DebugTabDrawer, EditorUiCommand, EditorUiContext, EditorUiState, GLASS_ACCENT,
    GLASS_AMBER, RightDockTab, WorkspaceCmd, apply_panel_compact_style, catalog_drawer,
    designs_drawer, fixtures_drawer, inspector_panel, outliner_drawer, panel_frame_with_opacity,
    presets_drawer,
};
use super::layout_solver::{AutoHeightBottomGeom, RightHudSlots};
use super::{FloatingHudRects, draw_hud_header_shell, overlay_panel_frame_with_opacity};

pub(super) struct RightAuxDrawers<'a> {
    pub draw_render: Box<dyn FnOnce(&mut egui::Ui) + 'a>,
    pub draw_debug: Option<DebugTabDrawer<'a>>,
}

pub(super) fn draw_right_scene_cards(
    ctx: &egui::Context,
    slots: &RightHudSlots,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
    rects: &mut FloatingHudRects,
) {
    let font_size_px = state.prefs.font_size_px;
    let panel_opacity = state.prefs.panel_opacity;
    if let Some(out_rect) = slots.outliner_rect {
        let rendered = draw_fixed_glass_card(
            ctx,
            "mp_hud_outliner_card",
            out_rect,
            panel_frame_with_opacity(panel_opacity),
            |ui| {
                apply_panel_compact_style(ui.style_mut(), font_size_px);
                outliner_drawer::draw_outliner_drawer(ui, state, data, commands);
            },
        );
        rects.outliner_card = Some(rendered);
    }

    if let Some(insp_max) = slots.inspector_max_rect {
        rects.inspector_card = Some(draw_right_inspector_card(
            ctx, insp_max, state, data, commands,
        ));
    }
}

pub(super) fn draw_right_inspector_card(
    ctx: &egui::Context,
    insp_max: Rect,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) -> Rect {
    let font_size_px = state.prefs.font_size_px;
    let panel_opacity = state.prefs.panel_opacity;
    draw_auto_height_glass_card(
        ctx,
        "mp_hud_inspector_card",
        insp_max.min,
        insp_max.width(),
        insp_max.height(),
        panel_frame_with_opacity(panel_opacity),
        |ui, _max_inner_h| {
            apply_panel_compact_style(ui.style_mut(), font_size_px);
            inspector_panel::draw_inspector_panel(ui, state, data, commands);
        },
    )
}

pub(super) fn draw_right_auxiliary_panel(
    ctx: &egui::Context,
    slots: &RightHudSlots,
    active_right_tab: RightDockTab,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
    drawers: RightAuxDrawers<'_>,
) -> Option<Rect> {
    let panel_rect = slots.right_panel_rect?;
    let lang = state.prefs.ui_lang;
    let font_size_px = state.prefs.font_size_px;
    let title = match active_right_tab {
        RightDockTab::Atmosphere => lang.t("hud.right_panel.atmosphere"),
        RightDockTab::DebugCompare => lang.t("hud.right_panel.debug_compare"),
        RightDockTab::Scene => lang.t("hud.outliner"),
    };
    let rendered = draw_auto_height_glass_card(
        ctx,
        "mp_hud_right_panel",
        panel_rect.min,
        panel_rect.width(),
        panel_rect.height(),
        overlay_panel_frame_with_opacity(state.prefs.panel_opacity),
        |ui, max_inner_h| {
            apply_panel_compact_style(ui.style_mut(), font_size_px);
            let start_y = ui.cursor().top();
            draw_floating_panel_header(ui, title, lang, || {
                state.dock.right_tab = RightDockTab::Scene;
            });
            let used_h = (ui.cursor().top() - start_y).max(0.0);
            let scroll_max_h = (max_inner_h - used_h).max(80.0);
            match active_right_tab {
                RightDockTab::Atmosphere => {
                    theme::VScroll::new("mp_render_tab_scroll")
                        .max_height(scroll_max_h)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            (drawers.draw_render)(ui);
                            ui.add_space(6.0);
                            draw_atmosphere_quick_helpers(ui, lang, data, commands);
                        });
                }
                RightDockTab::DebugCompare => {
                    if let Some(draw_dbg) = drawers.draw_debug {
                        theme::VScroll::new("mp_ab_tab_scroll")
                            .max_height(scroll_max_h)
                            .auto_shrink([false, true])
                            .show(ui, draw_dbg);
                    }
                }
                RightDockTab::Scene => {}
            }
        },
    );
    Some(rendered)
}

fn draw_atmosphere_quick_helpers(
    ui: &mut egui::Ui,
    lang: UiLanguage,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    egui::CollapsingHeader::new(lang.t("hud.atmosphere.display_helpers"))
        .id_salt("mp_atmo_quick_helpers_hdr")
        .default_open(true)
        .show(ui, |ui| {
            let mut light_helpers = data.show_light_helpers;
            if ui
                .checkbox(
                    &mut light_helpers,
                    lang.t("hud.atmosphere.show_light_helpers"),
                )
                .changed()
            {
                commands.push(WorkspaceCmd::SetShowLightHelpers(light_helpers).into());
            }
        });
}

fn draw_floating_panel_header(
    ui: &mut egui::Ui,
    title: &str,
    lang: UiLanguage,
    on_close: impl FnOnce(),
) {
    // Auxiliary right panels fall back to the Outliner rather than closing
    // the whole dock, so the button is labelled for what it does.
    if draw_hud_header_shell(ui, lang.t("hud.back_to_outliner_esc"), |ui| {
        ui.add(egui::Label::new(RichText::new(title).strong()).truncate());
    }) {
        on_close();
    }
}

pub(super) fn draw_fixtures_bottom_overlay(
    ctx: &egui::Context,
    geom: AutoHeightBottomGeom,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) -> Rect {
    let frame = overlay_panel_frame_with_opacity(state.prefs.panel_opacity);
    let margin = frame.total_margin().sum();
    let inner_w = (geom.width - margin.x).max(40.0);
    let max_inner_h = (geom.max_outer_h - margin.y).max(120.0);
    let font_size_px = state.prefs.font_size_px;
    let area = egui::Area::new(egui::Id::new("mp_hud_bottom_overlay_fixtures"))
        .fixed_pos(Pos2::new(geom.left, geom.bottom))
        .pivot(Align2::LEFT_BOTTOM)
        .constrain(false)
        .interactable(true)
        .show(ctx, |ui| {
            frame.show(ui, |ui| {
                apply_panel_compact_style(ui.style_mut(), font_size_px);
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                let start = ui.cursor().min;
                let max_rect = Rect::from_min_size(start, Vec2::new(inner_w, max_inner_h));
                let mut child = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(max_rect)
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                apply_panel_compact_style(child.style_mut(), font_size_px);
                child.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                child.set_width(inner_w);
                child.set_max_width(inner_w);
                child.set_max_height(max_inner_h);
                child.set_clip_rect(child.clip_rect().intersect(max_rect));

                let start_y = child.cursor().top();
                draw_bottom_overlay_header(&mut child, state, data.session.active_scope());
                let header_h = (child.cursor().top() - start_y).max(0.0);
                let scroll_max_h = (max_inner_h - header_h).max(120.0);
                theme::VScroll::new("mp_fixtures_scroll")
                    .max_height(scroll_max_h)
                    .auto_shrink([false, true])
                    .show(&mut child, |ui| {
                        ui.set_width(ui.available_width());
                        fixtures_drawer::draw_fixtures_contents(ui, state, data, commands);
                    });
                let used_h = child.min_rect().height().clamp(1.0, max_inner_h);
                ui.allocate_space(Vec2::new(inner_w, used_h));
            });
        });
    area.response.rect
}

pub(super) fn draw_bottom_overlay(
    ctx: &egui::Context,
    rect: Rect,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) -> Rect {
    let font_size_px = state.prefs.font_size_px;
    let overlay_frame = overlay_panel_frame_with_opacity(state.prefs.panel_opacity);
    draw_fixed_glass_card(ctx, "mp_hud_bottom_overlay", rect, overlay_frame, |ui| {
        apply_panel_compact_style(ui.style_mut(), font_size_px);
        draw_bottom_overlay_header(ui, state, data.session.active_scope());
        match state.dock.bottom_tab {
            BottomDockTab::Catalog => {
                catalog_drawer::draw_catalog_drawer(ui, state, data, commands);
            }
            BottomDockTab::Designs => {
                designs_drawer::draw_designs_drawer(ui, state, data, commands);
            }
            BottomDockTab::Fixtures => {
                fixtures_drawer::draw_fixtures_drawer(ui, state, data, commands);
            }
            BottomDockTab::Presets => {
                presets_drawer::draw_presets_drawer(ui, state, data, commands);
            }
        }
    })
}

fn draw_bottom_overlay_header(ui: &mut egui::Ui, state: &mut EditorUiState, scope: ZoneScope) {
    let lang = state.prefs.ui_lang;
    let row_h = theme::control_h(ui);
    let fixtures_label = if scope == ZoneScope::Exterior {
        lang.t("hud.tab.exterior")
    } else {
        lang.t("hud.tab.fixtures")
    };
    let fixtures_base = if scope == ZoneScope::Exterior {
        lang.t("hud.tab.exterior_tip")
    } else {
        lang.t("hud.fixtures_renovation")
    };
    let fixtures_tip = state.prefs.keybinds.hint_suffix(
        crate::keybinds::ShortcutAction::ToggleFixturesDrawer,
        fixtures_base,
    );
    let cat_keys = state.prefs.keybinds.joined_pair(
        crate::keybinds::ShortcutAction::ToggleCatalogDrawer,
        crate::keybinds::ShortcutAction::FocusCatalogSearch,
    );
    let cat_base = lang.t("hud.tab.catalog_tip");
    let cat_tip = if cat_keys.is_empty() {
        cat_base.to_owned()
    } else {
        format!("{cat_base} ({cat_keys})")
    };
    let presets_tip = state.prefs.keybinds.hint_suffix(
        crate::keybinds::ShortcutAction::TogglePresetsDrawer,
        lang.t("hud.tab.presets_tip"),
    );
    let tabs = [
        (BottomDockTab::Catalog, lang.t("hud.tab.catalog"), cat_tip),
        (
            BottomDockTab::Designs,
            lang.t("hud.tab.designs"),
            lang.t("hud.tab.designs_tip").to_owned(),
        ),
        (BottomDockTab::Fixtures, fixtures_label, fixtures_tip),
        (
            BottomDockTab::Presets,
            lang.t("hud.tab.presets"),
            presets_tip,
        ),
    ];
    let mut next_tab = None;
    let mut clear_fav = false;
    let mut clear_role = false;
    if draw_hud_header_shell(ui, lang.t("hud.close_esc"), |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().interact_size.y = row_h;
            ui.spacing_mut().item_spacing.x = theme::sp::S;
            for (tab, label, tip) in tabs {
                if draw_overlay_tab_button(ui, state.dock.bottom_tab == tab, label, row_h, &tip)
                    .clicked()
                {
                    next_tab = Some(tab);
                }
            }
            if state.dock.bottom_tab == BottomDockTab::Catalog {
                let (f, r) = draw_active_catalog_filter_badge(ui, state, scope);
                clear_fav = f;
                clear_role = r;
            }
        });
    }) {
        state.dock.bottom_dock_open = false;
        state.dock.restore_bottom_dock_after_ghost = false;
        state.modals.catalog_fav_menu = None;
    }
    if let Some(tab) = next_tab {
        state.select_bottom_tab(tab);
    }
    if clear_fav {
        state.catalog.favorites_only = false;
        state.catalog.role = None;
    } else if clear_role {
        state.catalog.role = None;
    }
}

fn draw_active_catalog_filter_badge(
    ui: &mut egui::Ui,
    state: &EditorUiState,
    scope: ZoneScope,
) -> (bool, bool) {
    let lang = state.prefs.ui_lang;
    let all_lbl = lang.t("hud.filter.all");
    let effective_role = state.catalog.role.filter(|r| r.scope() == scope);
    if state.catalog.favorites_only {
        ui.label(
            RichText::new(lang.t("hud.filter.favorites"))
                .small()
                .strong()
                .color(GLASS_AMBER),
        );
        let cleared = ui
            .small_button(all_lbl)
            .on_hover_text(lang.t("hud.filter.clear_favorites_tip"))
            .clicked();
        (cleared, false)
    } else if let Some(role) = effective_role {
        ui.label(
            RichText::new(role_label(lang, role))
                .small()
                .strong()
                .color(GLASS_ACCENT),
        );
        let cleared = ui
            .small_button(all_lbl)
            .on_hover_text(lang.t("hud.filter.show_all_categories_tip"))
            .clicked();
        (false, cleared)
    } else {
        (false, false)
    }
}

fn draw_overlay_tab_button(
    ui: &mut egui::Ui,
    active: bool,
    label: &str,
    height: f32,
    tooltip: &str,
) -> egui::Response {
    let fill = if active {
        theme::GLASS_ACCENT_TINT
    } else {
        Color32::TRANSPARENT
    };
    let text_color = if active {
        theme::GLASS_ACCENT_TEXT
    } else {
        theme::GLASS_TEXT_DIM
    };
    let stroke = Stroke::NONE;
    let text = if active {
        RichText::new(label).strong().color(text_color)
    } else {
        RichText::new(label).color(text_color)
    };
    let btn = egui::Button::new(text)
        .fill(fill)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(theme::radius::CTRL))
        .min_size(Vec2::new(0.0, height));
    ui.add(btn).on_hover_text(tooltip)
}

fn draw_auto_height_glass_card(
    ctx: &egui::Context,
    id: &str,
    pos: Pos2,
    width: f32,
    max_height: f32,
    frame: Frame,
    add_contents: impl FnOnce(&mut egui::Ui, f32),
) -> Rect {
    let margin = frame.total_margin().sum();
    let inner_w = (width - margin.x).max(40.0);
    let max_inner_h = (max_height - margin.y).max(40.0);
    let area = egui::Area::new(egui::Id::new(id))
        .fixed_pos(pos)
        .constrain(false)
        .interactable(true)
        .show(ctx, |ui| {
            frame.show(ui, |ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                let start = ui.cursor().min;
                let max_rect = Rect::from_min_size(start, Vec2::new(inner_w, max_inner_h));
                let mut child = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(max_rect)
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                child.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                child.set_width(inner_w);
                child.set_max_width(inner_w);
                child.set_max_height(max_inner_h);
                child.set_clip_rect(child.clip_rect().intersect(max_rect));
                add_contents(&mut child, max_inner_h);
                let used_h = child.min_rect().height().clamp(1.0, max_inner_h);
                ui.allocate_space(Vec2::new(inner_w, used_h));
            });
        });
    area.response.rect
}

fn draw_fixed_glass_card(
    ctx: &egui::Context,
    id: &str,
    rect: Rect,
    frame: Frame,
    add_contents: impl FnOnce(&mut egui::Ui),
) -> Rect {
    let margin = frame.total_margin().sum();
    let inner_w = (rect.width() - margin.x).max(40.0);
    let inner_h = (rect.height() - margin.y).max(40.0);
    let area = egui::Area::new(egui::Id::new(id))
        .fixed_pos(rect.min)
        .constrain(false)
        .interactable(true)
        .show(ctx, |ui| {
            frame.show(ui, |ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                let (_, exact_rect) = ui.allocate_space(Vec2::new(inner_w, inner_h));
                let mut child = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(exact_rect)
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                child.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                child.set_max_width(exact_rect.width());
                child.set_max_height(exact_rect.height());
                child.set_clip_rect(child.clip_rect().intersect(exact_rect));
                add_contents(&mut child);
            });
        });
    area.response.rect
}
