use egui::{Align2, Color32, CornerRadius, Frame, Margin, Pos2, Rect, RichText, Stroke, Vec2};

use crate::catalog::types::CatalogRole;
use crate::i18n::{UiLanguage, role_label};
use crate::scene::ids::ZoneScope;
use crate::window::arbitration::WorkspaceMode;

use super::icons::{IconKind, icon_text_full_width_button, role_icon_kind, selectable_icon_button};
use super::theme::{self, ButtonTone};
use super::{
    BottomDockTab, DebugTabDrawer, EditorUiCommand, EditorUiContext, EditorUiState, GLASS_ACCENT,
    GLASS_AMBER, GLASS_BORDER, GLASS_MUTED, GLASS_TEXT, LeftDrawerTab, RightDockTab,
    catalog_drawer, designs_drawer, fixtures_drawer, inspector_panel, outliner_drawer, panel_frame,
    presets_drawer, top_bar,
};

const HUD_EDGE_MARGIN: f32 = 10.0;
const HUD_BOTTOM_MARGIN: f32 = 12.0;
const HUD_CARD_GAP: f32 = 8.0;
const OVERLAY_GAP: f32 = 10.0;
const RAIL_BTN_SIDE: f32 = 28.0;
const STRIP_BTN_SIDE: f32 = 28.0;

#[cfg(test)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct UtilityStripButtons {
    pub outliner: Rect,
    pub atmosphere: Rect,
    pub debug: Option<Rect>,
    pub fixtures: Rect,
    pub presets: Rect,
    pub hud_hide: Rect,
    pub settings: Rect,
}

#[cfg(test)]
impl Default for UtilityStripButtons {
    fn default() -> Self {
        Self {
            outliner: Rect::NOTHING,
            atmosphere: Rect::NOTHING,
            debug: None,
            fixtures: Rect::NOTHING,
            presets: Rect::NOTHING,
            hud_hide: Rect::NOTHING,
            settings: Rect::NOTHING,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct FloatingHudRects {
    pub top_left_pill: Option<Rect>,
    pub category_rail: Option<Rect>,
    pub bottom_overlay: Option<Rect>,
    pub utility_strip: Option<Rect>,
    #[cfg(test)]
    pub utility_buttons: UtilityStripButtons,
    pub outliner_card: Option<Rect>,
    pub inspector_card: Option<Rect>,
    pub right_panel: Option<Rect>,
}

#[derive(Clone, Copy, Debug)]
struct RightHudSlots {
    right_card_left: f32,
    outliner_rect: Option<Rect>,
    inspector_max_rect: Option<Rect>,
    right_panel_rect: Option<Rect>,
}

pub(crate) fn draw_floating_hud_measured(
    ctx: &egui::Context,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
    draw_render_tab: impl FnOnce(&mut egui::Ui),
    draw_debug_tab: Option<DebugTabDrawer<'_>>,
) -> FloatingHudRects {
    if !state.bottom_dock_open || state.bottom_tab != BottomDockTab::Catalog {
        state.catalog_fav_menu = None;
    }

    let screen = ctx.screen_rect();
    let has_debug = draw_debug_tab.is_some();
    let active_right_tab = state.effective_right_tab(has_debug);
    let show_inspector = !data.session.selection.is_empty() || state.inspector_pinned;

    #[cfg(test)]
    let (utility_strip, utility_buttons) =
        draw_utility_strip(ctx, screen, state, active_right_tab, has_debug, commands);
    #[cfg(not(test))]
    let utility_strip =
        draw_utility_strip(ctx, screen, state, active_right_tab, has_debug, commands);
    let top_left_max_w =
        (utility_strip.left() - screen.left() - HUD_EDGE_MARGIN - OVERLAY_GAP).max(320.0);

    let top_left_pill = draw_top_left_pill(ctx, screen, state, data, top_left_max_w, commands);
    let category_rail =
        draw_category_launcher_rail(ctx, screen, state, data.session.active_scope());

    let right_top_y = utility_strip.bottom() + HUD_CARD_GAP;
    let right_slots =
        compute_right_hud_slots(screen, right_top_y, state, active_right_tab, show_inspector);

    let mut rects = FloatingHudRects {
        top_left_pill: Some(top_left_pill),
        category_rail: Some(category_rail),
        bottom_overlay: None,
        utility_strip: Some(utility_strip),
        #[cfg(test)]
        utility_buttons,
        outliner_card: None,
        inspector_card: None,
        right_panel: None,
    };

    if state.right_dock_open {
        if active_right_tab == RightDockTab::Scene {
            draw_right_scene_cards(ctx, &right_slots, state, data, commands, &mut rects);
        } else {
            rects.right_panel = draw_right_auxiliary_panel(
                ctx,
                &right_slots,
                active_right_tab,
                state,
                data,
                commands,
                RightAuxDrawers {
                    draw_render: Box::new(draw_render_tab),
                    draw_debug: draw_debug_tab,
                },
            );
        }
    }

    let actual_right_hud_bottom = rects
        .inspector_card
        .or(rects.outliner_card)
        .or(rects.right_panel)
        .map_or(utility_strip.bottom(), |r| r.bottom());

    if state.bottom_dock_open {
        let layout = BottomOverlayInputs {
            screen,
            top_left_pill,
            category_rail,
            utility_strip,
            right_card_left: right_slots.right_card_left,
            actual_right_hud_bottom,
            right_dock_open: state.right_dock_open,
        };
        let rendered = if state.bottom_tab == BottomDockTab::Fixtures {
            let geom = compute_fixtures_overlay_geom(&layout);
            draw_fixtures_bottom_overlay(ctx, geom, state, data, commands)
        } else {
            let overlay_rect = compute_bottom_overlay_rect(&layout);
            draw_bottom_overlay(ctx, overlay_rect, state, data, commands)
        };
        rects.bottom_overlay = Some(rendered);
    }

    rects
}

fn compute_right_hud_slots(
    screen: Rect,
    top_y: f32,
    state: &EditorUiState,
    active_right_tab: RightDockTab,
    show_inspector: bool,
) -> RightHudSlots {
    let screen_w = screen.width().max(320.0);
    let screen_h = screen.height().max(320.0);
    let panel_px = super::panel_font_size_px(state.font_size_px);
    let right_w = (246.0 * panel_px / 12.0)
        .round()
        .clamp(238.0, 320.0)
        .min((screen_w - 140.0).max(200.0));
    let right_edge = screen.right() - HUD_EDGE_MARGIN;
    let right_card_left = (right_edge - right_w).max(screen.left() + 60.0);

    if !state.right_dock_open {
        return RightHudSlots {
            right_card_left,
            outliner_rect: None,
            inspector_max_rect: None,
            right_panel_rect: None,
        };
    }

    if active_right_tab != RightDockTab::Scene {
        let panel_h = (screen.bottom() - top_y - HUD_BOTTOM_MARGIN).max(160.0);
        let panel_rect = Rect::from_min_size(
            Pos2::new(right_card_left, top_y),
            Vec2::new(right_w, panel_h),
        );
        return RightHudSlots {
            right_card_left,
            outliner_rect: None,
            inspector_max_rect: None,
            right_panel_rect: Some(panel_rect),
        };
    }

    if show_inspector && state.inspector_expanded {
        let insp_max_h = (screen.bottom() - top_y - HUD_BOTTOM_MARGIN).max(160.0);
        let insp_rect = Rect::from_min_size(
            Pos2::new(right_card_left, top_y),
            Vec2::new(right_w, insp_max_h),
        );
        return RightHudSlots {
            right_card_left,
            outliner_rect: None,
            inspector_max_rect: Some(insp_rect),
            right_panel_rect: None,
        };
    }

    if show_inspector {
        let max_out_h = (screen.bottom() - top_y - 220.0).max(150.0);
        let out_h = (screen_h * 0.40).clamp(200.0, 300.0).min(max_out_h);
        let out_rect =
            Rect::from_min_size(Pos2::new(right_card_left, top_y), Vec2::new(right_w, out_h));
        let insp_top = out_rect.bottom() + HUD_CARD_GAP;
        let insp_max_h = (screen.bottom() - insp_top - HUD_BOTTOM_MARGIN).max(160.0);
        let insp_rect = Rect::from_min_size(
            Pos2::new(right_card_left, insp_top),
            Vec2::new(right_w, insp_max_h),
        );
        return RightHudSlots {
            right_card_left,
            outliner_rect: Some(out_rect),
            inspector_max_rect: Some(insp_rect),
            right_panel_rect: None,
        };
    }

    let out_h = (screen_h * 0.48)
        .clamp(220.0, 364.0)
        .min((screen.bottom() - top_y - 24.0).max(140.0));
    let out_rect =
        Rect::from_min_size(Pos2::new(right_card_left, top_y), Vec2::new(right_w, out_h));
    RightHudSlots {
        right_card_left,
        outliner_rect: Some(out_rect),
        inspector_max_rect: None,
        right_panel_rect: None,
    }
}

#[derive(Clone, Copy)]
struct BottomOverlayInputs {
    screen: Rect,
    top_left_pill: Rect,
    category_rail: Rect,
    utility_strip: Rect,
    right_card_left: f32,
    actual_right_hud_bottom: f32,
    right_dock_open: bool,
}

#[derive(Clone, Copy)]
struct AutoHeightBottomGeom {
    left: f32,
    bottom: f32,
    width: f32,
    max_outer_h: f32,
}

fn compute_overlay_width(inputs: &BottomOverlayInputs, worst_top: f32) -> (f32, f32) {
    let screen_w = inputs.screen.width().max(320.0);
    let overlay_left = inputs.category_rail.right() + OVERLAY_GAP;
    let focused_max_w = (screen_w * 0.66).clamp(480.0, 840.0);

    let mut overlay_right =
        (overlay_left + focused_max_w).min(inputs.screen.right() - HUD_EDGE_MARGIN);
    if inputs.right_dock_open && inputs.actual_right_hud_bottom + HUD_CARD_GAP > worst_top {
        overlay_right = overlay_right.min(inputs.right_card_left - OVERLAY_GAP);
    } else if inputs.utility_strip.bottom() + HUD_CARD_GAP > worst_top {
        overlay_right = overlay_right.min(inputs.utility_strip.left() - OVERLAY_GAP);
    }
    let overlay_w = (overlay_right - overlay_left).max(260.0);
    (overlay_left, overlay_w)
}

fn compute_bottom_overlay_rect(inputs: &BottomOverlayInputs) -> Rect {
    let screen_h = inputs.screen.height().max(320.0);
    let overlay_h = (screen_h * 0.36)
        .clamp(200.0, 372.0)
        .min((screen_h - 96.0).max(160.0));
    let overlay_bottom = inputs.screen.bottom() - HUD_BOTTOM_MARGIN;
    let overlay_top = overlay_bottom - overlay_h;
    let (overlay_left, overlay_w) = compute_overlay_width(inputs, overlay_top);
    Rect::from_min_size(
        Pos2::new(overlay_left, overlay_top),
        Vec2::new(overlay_w, overlay_h),
    )
}

fn compute_fixtures_overlay_geom(inputs: &BottomOverlayInputs) -> AutoHeightBottomGeom {
    let screen_h = inputs.screen.height().max(320.0);
    let overlay_bottom = inputs.screen.bottom() - HUD_BOTTOM_MARGIN;
    let top_clear = inputs.top_left_pill.bottom() + HUD_CARD_GAP;
    let max_outer_h = (screen_h * 0.68)
        .clamp(280.0, (screen_h - 84.0).max(200.0))
        .min((overlay_bottom - top_clear).max(200.0));
    let worst_top = overlay_bottom - max_outer_h;
    let (left, width) = compute_overlay_width(inputs, worst_top);
    AutoHeightBottomGeom {
        left,
        bottom: overlay_bottom,
        width,
        max_outer_h,
    }
}

fn draw_top_left_pill(
    ctx: &egui::Context,
    screen: Rect,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    max_outer_w: f32,
    commands: &mut Vec<EditorUiCommand>,
) -> Rect {
    let frame = hud_pill_frame();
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

fn draw_category_launcher_rail(
    ctx: &egui::Context,
    screen: Rect,
    state: &mut EditorUiState,
    scope: ZoneScope,
) -> Rect {
    let lang = state.ui_lang;
    let catalog_open = state.bottom_dock_open && state.bottom_tab == BottomDockTab::Catalog;
    let designs_open = state.bottom_dock_open && state.bottom_tab == BottomDockTab::Designs;
    let roles = CatalogRole::for_scope(scope);
    let effective_role = state.catalog.role.filter(|r| r.scope() == scope);
    let btn_size = Vec2::splat(RAIL_BTN_SIDE);
    let frame = hud_rail_frame();
    let pad_y = frame.total_margin().sum().y;
    let spacing_y = 2.0;
    let item_count = (roles.len() + 3) as f32;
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
                if selectable_icon_button(
                    ui,
                    search_active,
                    IconKind::Search,
                    btn_size,
                    GLASS_TEXT,
                    &state.keybinds.hint_suffix(
                        crate::keybinds::ShortcutAction::FocusCatalogSearch,
                        lang.pick(
                            "가구 카탈로그 검색",
                            "Search Furniture Catalog",
                            "家具カタログ検索",
                        ),
                    ),
                )
                .clicked()
                {
                    state.focus_catalog_search();
                }

                let fav_active = catalog_open && state.catalog.favorites_only;
                let fav_color = if fav_active { GLASS_AMBER } else { GLASS_MUTED };
                if selectable_icon_button(
                    ui,
                    fav_active,
                    IconKind::Star,
                    btn_size,
                    fav_color,
                    lang.pick("즐겨찾기 가구", "Favorite Furniture", "お気に入り家具"),
                )
                .clicked()
                {
                    state.toggle_catalog_favorites();
                }

                if selectable_icon_button(
                    ui,
                    designs_open,
                    IconKind::Designs,
                    btn_size,
                    GLASS_TEXT,
                    lang.pick(
                        "조합 가구 디자인",
                        "Custom Furniture Designs",
                        "カスタム家具デザイン",
                    ),
                )
                .clicked()
                {
                    state.toggle_bottom_tab(BottomDockTab::Designs);
                }

                draw_rail_divider(ui, RAIL_BTN_SIDE);

                for &role in roles {
                    let active = catalog_open
                        && !state.catalog.favorites_only
                        && effective_role == Some(role);
                    if selectable_icon_button(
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
type UtilityStripReturn = (Rect, UtilityStripButtons);
#[cfg(not(test))]
type UtilityStripReturn = Rect;

fn draw_utility_strip(
    ctx: &egui::Context,
    screen: Rect,
    state: &mut EditorUiState,
    active_right_tab: RightDockTab,
    has_debug: bool,
    commands: &mut Vec<EditorUiCommand>,
) -> UtilityStripReturn {
    let spacing_x = 3.0;
    let divider_w = 7.0;
    let btn_count = if has_debug { 7 } else { 6 };
    let divider_count = 2usize;
    let inner_w = btn_count as f32 * STRIP_BTN_SIDE
        + divider_count as f32 * divider_w
        + (btn_count + divider_count - 1) as f32 * spacing_x;
    let frame = hud_utility_bar_frame();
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
    let lang = state.ui_lang;
    let btn_size = Vec2::splat(STRIP_BTN_SIDE);
    let outliner_active = state.right_dock_open && active_right_tab == RightDockTab::Scene;
    let out_resp = selectable_icon_button(
        ui,
        outliner_active,
        IconKind::Outliner,
        btn_size,
        GLASS_TEXT,
        &state.keybinds.hint_suffix(
            crate::keybinds::ShortcutAction::ToggleOutlinerDrawer,
            lang.pick("배치 목록", "Outliner", "配置リスト"),
        ),
    );
    if out_resp.clicked() {
        state.toggle_right_tab(RightDockTab::Scene);
    }

    let atmo_active = state.right_dock_open && active_right_tab == RightDockTab::Atmosphere;
    let atmo_resp = selectable_icon_button(
        ui,
        atmo_active,
        IconKind::Sun,
        btn_size,
        if atmo_active { GLASS_AMBER } else { GLASS_TEXT },
        &state.keybinds.hint_suffix(
            crate::keybinds::ShortcutAction::ToggleRenderDrawer,
            lang.pick(
                "씬 환경 · 조명",
                "Scene Atmosphere & Lighting",
                "シーン環境・照明",
            ),
        ),
    );
    if atmo_resp.clicked() {
        state.toggle_right_tab(RightDockTab::Atmosphere);
    }

    let dbg_rect = if has_debug {
        let dbg_active = state.right_dock_open && active_right_tab == RightDockTab::DebugCompare;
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
    let lang = state.ui_lang;
    let btn_size = Vec2::splat(STRIP_BTN_SIDE);
    let fixtures_active = state.bottom_dock_open && state.bottom_tab == BottomDockTab::Fixtures;
    let fix_resp = selectable_icon_button(
        ui,
        fixtures_active,
        IconKind::Fixtures,
        btn_size,
        GLASS_TEXT,
        &state.keybinds.hint_suffix(
            crate::keybinds::ShortcutAction::ToggleFixturesDrawer,
            lang.pick(
                "내장재 · 리노베이션",
                "Fixtures & Renovation",
                "内装・リフォーム",
            ),
        ),
    );
    if fix_resp.clicked() {
        state.toggle_bottom_tab(BottomDockTab::Fixtures);
    }

    let presets_active = state.bottom_dock_open && state.bottom_tab == BottomDockTab::Presets;
    let pre_resp = selectable_icon_button(
        ui,
        presets_active,
        IconKind::Presets,
        btn_size,
        GLASS_TEXT,
        &state.keybinds.hint_suffix(
            crate::keybinds::ShortcutAction::TogglePresetsDrawer,
            lang.pick("프리셋 관리", "Presets", "プリセット管理"),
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
    let lang = state.ui_lang;
    let btn_size = Vec2::splat(STRIP_BTN_SIDE);
    let kb = &state.keybinds;
    let ui_key = kb.label(crate::keybinds::ShortcutAction::ToggleUiMode);
    let hide_tip = match lang {
        UiLanguage::Ko => {
            if ui_key.is_empty() {
                "HUD 숨기기 / 3D 보기 (Esc로 복귀)".to_owned()
            } else {
                format!("HUD 숨기기 / 3D 보기 ({ui_key} · Esc로 복귀)")
            }
        }
        UiLanguage::En => {
            if ui_key.is_empty() {
                "Hide HUD / 3D View (Esc to restore)".to_owned()
            } else {
                format!("Hide HUD / 3D View ({ui_key} · Esc to restore)")
            }
        }
        UiLanguage::Ja => {
            if ui_key.is_empty() {
                "HUD非表示 / 3D表示 (Escで復帰)".to_owned()
            } else {
                format!("HUD非表示 / 3D表示 ({ui_key}・Escで復帰)")
            }
        }
    };
    let hide_resp = selectable_icon_button(
        ui,
        false,
        IconKind::HudHide,
        btn_size,
        GLASS_TEXT,
        &hide_tip,
    );
    if hide_resp.clicked() {
        commands.push(EditorUiCommand::SetWorkspaceMode(WorkspaceMode::View));
    }

    let gear_resp = selectable_icon_button(
        ui,
        state.options_modal_open,
        IconKind::Gear,
        btn_size,
        GLASS_TEXT,
        &kb.hint_suffix(
            crate::keybinds::ShortcutAction::OpenSettings,
            lang.pick(
                "설정 (화면 · 그래픽 · 인터페이스 · 카메라)",
                "Settings (Display, Graphics, Interface, Controls)",
                "設定 (画面・グラフィック・UI・操作)",
            ),
        ),
    );
    if gear_resp.clicked() {
        state.options_modal_open = !state.options_modal_open;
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
    resp.on_hover_text(lang.pick("A/B 비교 도구", "A/B Compare Tool", "A/B 比較ツール"))
}

fn draw_right_scene_cards(
    ctx: &egui::Context,
    slots: &RightHudSlots,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
    rects: &mut FloatingHudRects,
) {
    let font_size_px = state.font_size_px;
    if let Some(out_rect) = slots.outliner_rect {
        let rendered =
            draw_fixed_glass_card(ctx, "mp_hud_outliner_card", out_rect, panel_frame(), |ui| {
                super::apply_panel_compact_style(ui.style_mut(), font_size_px);
                outliner_drawer::draw_outliner_drawer(ui, state, data, commands);
            });
        rects.outliner_card = Some(rendered);
    }

    if let Some(insp_max) = slots.inspector_max_rect {
        let rendered = draw_auto_height_glass_card(
            ctx,
            "mp_hud_inspector_card",
            insp_max.min,
            insp_max.width(),
            insp_max.height(),
            panel_frame(),
            |ui, max_inner_h| {
                super::apply_panel_compact_style(ui.style_mut(), font_size_px);
                let lang = state.ui_lang;
                if state.inspector_expanded {
                    let start_y = ui.cursor().top();
                    if icon_text_full_width_button(
                        ui,
                        false,
                        IconKind::ChevronLeft,
                        lang.pick(
                            "배치 목록 함께 보기",
                            "Show Outliner & Inspector",
                            "配置リストと一緒に表示",
                        ),
                        GLASS_ACCENT,
                        lang.pick(
                            "배치 목록과 선택 속성 분할 보기로 돌아가기",
                            "Return to split Outliner + Inspector view",
                            "配置リストとインスペクタの分割表示に戻る",
                        ),
                    )
                    .clicked()
                    {
                        state.inspector_expanded = false;
                    }
                    ui.add_space(4.0);
                    let top_used = (ui.cursor().top() - start_y).max(0.0);
                    let rem_h = (max_inner_h - top_used).max(80.0);
                    inspector_panel::draw_inspector_panel_bounded(ui, state, data, rem_h, commands);
                } else {
                    inspector_panel::draw_inspector_panel(ui, state, data, commands);
                }
            },
        );
        rects.inspector_card = Some(rendered);
    }
}

struct RightAuxDrawers<'a> {
    draw_render: Box<dyn FnOnce(&mut egui::Ui) + 'a>,
    draw_debug: Option<DebugTabDrawer<'a>>,
}

fn draw_right_auxiliary_panel(
    ctx: &egui::Context,
    slots: &RightHudSlots,
    active_right_tab: RightDockTab,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
    drawers: RightAuxDrawers<'_>,
) -> Option<Rect> {
    let panel_rect = slots.right_panel_rect?;
    let lang = state.ui_lang;
    let font_size_px = state.font_size_px;
    let title = match active_right_tab {
        RightDockTab::Atmosphere => lang.pick(
            "씬 환경 · 조명",
            "Atmosphere & Lighting",
            "シーン環境・照明",
        ),
        RightDockTab::DebugCompare => lang.pick("A/B 비교 도구", "A/B Compare", "A/B 比較ツール"),
        RightDockTab::Scene => lang.pick("배치 목록", "Outliner", "配置リスト"),
    };
    let rendered = draw_auto_height_glass_card(
        ctx,
        "mp_hud_right_panel",
        panel_rect.min,
        panel_rect.width(),
        panel_rect.height(),
        overlay_panel_frame(),
        |ui, max_inner_h| {
            super::apply_panel_compact_style(ui.style_mut(), font_size_px);
            let start_y = ui.cursor().top();
            draw_floating_panel_header(ui, title, lang, || {
                state.right_tab = RightDockTab::Scene;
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
    egui::CollapsingHeader::new(lang.pick("화면 표시 보조", "Display Helpers", "表示補助"))
        .id_salt("mp_atmo_quick_helpers_hdr")
        .default_open(true)
        .show(ui, |ui| {
            let mut light_helpers = data.show_light_helpers;
            if ui
                .checkbox(
                    &mut light_helpers,
                    lang.pick("광원 헬퍼 표시", "Show Light Helpers", "光源ヘルパーを表示"),
                )
                .changed()
            {
                commands.push(EditorUiCommand::SetShowLightHelpers(light_helpers));
            }
        });
}

fn draw_hud_header_shell(
    ui: &mut egui::Ui,
    lang: UiLanguage,
    add_left: impl FnOnce(&mut egui::Ui),
) -> bool {
    let mut close_clicked = false;
    let close_tip = lang.pick("닫기 (Esc)", "Close (Esc)", "閉じる (Esc)");
    egui::Sides::new().show(ui, add_left, |ui| {
        if theme::icon_btn(ui, IconKind::Close, ButtonTone::Ghost, true, close_tip).clicked() {
            close_clicked = true;
        }
    });
    theme::hairline(ui);
    close_clicked
}

fn draw_floating_panel_header(
    ui: &mut egui::Ui,
    title: &str,
    lang: UiLanguage,
    on_close: impl FnOnce(),
) {
    if draw_hud_header_shell(ui, lang, |ui| {
        ui.add(egui::Label::new(RichText::new(title).strong()).truncate());
    }) {
        on_close();
    }
}

fn draw_fixtures_bottom_overlay(
    ctx: &egui::Context,
    geom: AutoHeightBottomGeom,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) -> Rect {
    let frame = overlay_panel_frame();
    let margin = frame.total_margin().sum();
    let inner_w = (geom.width - margin.x).max(40.0);
    let max_inner_h = (geom.max_outer_h - margin.y).max(120.0);
    let font_size_px = state.font_size_px;
    let area = egui::Area::new(egui::Id::new("mp_hud_bottom_overlay_fixtures"))
        .fixed_pos(Pos2::new(geom.left, geom.bottom))
        .pivot(Align2::LEFT_BOTTOM)
        .constrain(false)
        .interactable(true)
        .show(ctx, |ui| {
            frame.show(ui, |ui| {
                super::apply_panel_compact_style(ui.style_mut(), font_size_px);
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                let start = ui.cursor().min;
                let max_rect = Rect::from_min_size(start, Vec2::new(inner_w, max_inner_h));
                let mut child = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(max_rect)
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                super::apply_panel_compact_style(child.style_mut(), font_size_px);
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

fn draw_bottom_overlay(
    ctx: &egui::Context,
    rect: Rect,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) -> Rect {
    let font_size_px = state.font_size_px;
    draw_fixed_glass_card(
        ctx,
        "mp_hud_bottom_overlay",
        rect,
        overlay_panel_frame(),
        |ui| {
            super::apply_panel_compact_style(ui.style_mut(), font_size_px);
            draw_bottom_overlay_header(ui, state, data.session.active_scope());
            match state.bottom_tab {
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
        },
    )
}

fn draw_bottom_overlay_header(ui: &mut egui::Ui, state: &mut EditorUiState, scope: ZoneScope) {
    let lang = state.ui_lang;
    let row_h = theme::control_h(ui);
    let fixtures_label = if scope == ZoneScope::Exterior {
        lang.pick("외장재", "Exterior", "外装")
    } else {
        lang.pick("내장재", "Fixtures", "内装")
    };
    let fixtures_base = if scope == ZoneScope::Exterior {
        lang.pick(
            "외장재 · 마당 입구",
            "Exterior Fixtures & Entrance",
            "外装・入り口",
        )
    } else {
        lang.pick(
            "내장재 · 리노베이션",
            "Fixtures & Renovation",
            "内装・リフォーム",
        )
    };
    let fixtures_tip = state.keybinds.hint_suffix(
        crate::keybinds::ShortcutAction::ToggleFixturesDrawer,
        fixtures_base,
    );
    let cat_keys = state.keybinds.joined_pair(
        crate::keybinds::ShortcutAction::ToggleCatalogDrawer,
        crate::keybinds::ShortcutAction::FocusCatalogSearch,
    );
    let cat_base = lang.pick("가구 카탈로그", "Furniture Catalog", "家具カタログ");
    let cat_tip = if cat_keys.is_empty() {
        cat_base.to_owned()
    } else {
        format!("{cat_base} ({cat_keys})")
    };
    let presets_tip = state.keybinds.hint_suffix(
        crate::keybinds::ShortcutAction::TogglePresetsDrawer,
        lang.pick("프리셋 관리", "Presets Manager", "プリセット管理"),
    );
    let tabs = [
        (
            BottomDockTab::Catalog,
            lang.pick("카탈로그", "Catalog", "カタログ"),
            cat_tip,
        ),
        (
            BottomDockTab::Designs,
            lang.pick("디자인", "Designs", "デザイン"),
            lang.pick(
                "조합 가구 디자인 저장 및 배치",
                "Save and place custom furniture designs",
                "組み合わせ家具デザインの保存・配置",
            )
            .to_owned(),
        ),
        (BottomDockTab::Fixtures, fixtures_label, fixtures_tip),
        (
            BottomDockTab::Presets,
            lang.pick("프리셋", "Presets", "プリセット"),
            presets_tip,
        ),
    ];
    let mut next_tab = None;
    let mut clear_fav = false;
    let mut clear_role = false;
    if draw_hud_header_shell(ui, lang, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().interact_size.y = row_h;
            ui.spacing_mut().item_spacing.x = theme::sp::S;
            for (tab, label, tip) in tabs {
                if draw_overlay_tab_button(ui, state.bottom_tab == tab, label, row_h, &tip)
                    .clicked()
                {
                    next_tab = Some(tab);
                }
            }
            if state.bottom_tab == BottomDockTab::Catalog {
                let (f, r) = draw_active_catalog_filter_badge(ui, state, scope);
                clear_fav = f;
                clear_role = r;
            }
        });
    }) {
        state.bottom_dock_open = false;
        state.catalog_fav_menu = None;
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
    let lang = state.ui_lang;
    let all_lbl = lang.pick("전체", "All", "すべて");
    let effective_role = state.catalog.role.filter(|r| r.scope() == scope);
    if state.catalog.favorites_only {
        ui.label(
            RichText::new(lang.pick("즐겨찾기", "Favorites", "お気に入り"))
                .small()
                .strong()
                .color(GLASS_AMBER),
        );
        let cleared = ui
            .small_button(all_lbl)
            .on_hover_text(lang.pick(
                "카테고리 · 즐겨찾기 필터 해제",
                "Clear category and favorites filter",
                "カテゴリ・お気に入りフィルタを解除",
            ))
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
            .on_hover_text(lang.pick(
                "전체 카테고리 보기",
                "Show all categories",
                "すべてのカテゴリを表示",
            ))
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

fn hud_pill_frame() -> Frame {
    theme::shell_frame().inner_margin(Margin::symmetric(theme::sp::L as i8, 5))
}

fn hud_utility_bar_frame() -> Frame {
    theme::shell_frame().inner_margin(Margin::symmetric(theme::sp::M as i8, 5))
}

fn hud_rail_frame() -> Frame {
    theme::shell_frame().inner_margin(Margin::symmetric(theme::sp::M as i8, 5))
}

fn overlay_panel_frame() -> Frame {
    theme::overlay_frame()
}
