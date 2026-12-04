mod bars;
mod docks;
mod layout_solver;

use egui::{Frame, Rect};

use super::icons::IconKind;
use super::theme::{self, ButtonTone};
use super::{
    BottomDockTab, DebugTabDrawer, EditorUiCommand, EditorUiContext, EditorUiState, RightDockTab,
};

pub(super) const HUD_EDGE_MARGIN: f32 = 10.0;
pub(super) const HUD_BOTTOM_MARGIN: f32 = 12.0;
pub(super) const HUD_CARD_GAP: f32 = 8.0;
pub(super) const OVERLAY_GAP: f32 = 10.0;

#[cfg(test)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct UtilityStripButtons {
    pub outliner: Rect,
    pub atmosphere: Rect,
    pub debug: Option<Rect>,
    pub fixtures: Rect,
    pub controls: Rect,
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
            controls: Rect::NOTHING,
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

pub(crate) fn draw_floating_hud_measured(
    ctx: &egui::Context,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
    draw_render_tab: impl FnOnce(&mut egui::Ui),
    draw_debug_tab: Option<DebugTabDrawer<'_>>,
) -> FloatingHudRects {
    if !state.dock.bottom_dock_open || state.dock.bottom_tab != BottomDockTab::Catalog {
        state.modals.catalog_fav_menu = None;
    }

    let screen = ctx.screen_rect();
    let has_debug = draw_debug_tab.is_some();
    let active_right_tab = state.effective_right_tab(has_debug);
    let show_inspector = !data.session.selection.is_empty() || state.dock.inspector_pinned;

    let strip_spec = bars::UtilityStripSpec {
        active_right_tab,
        scope: data.session.active_scope(),
        has_debug,
    };
    #[cfg(test)]
    let (utility_strip, utility_buttons) =
        bars::draw_utility_strip(ctx, screen, state, strip_spec, commands);
    #[cfg(not(test))]
    let utility_strip = bars::draw_utility_strip(ctx, screen, state, strip_spec, commands);
    let top_left_max_w =
        (utility_strip.left() - screen.left() - HUD_EDGE_MARGIN - OVERLAY_GAP).max(320.0);

    let top_left_pill =
        bars::draw_top_left_pill(ctx, screen, state, data, top_left_max_w, commands);
    let category_rail =
        bars::draw_category_launcher_rail(ctx, screen, state, data.session.active_scope());

    let right_top_y = utility_strip.bottom() + HUD_CARD_GAP;
    let right_slots = layout_solver::compute_right_hud_slots(
        screen,
        right_top_y,
        state,
        active_right_tab,
        show_inspector,
    );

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

    super::picker_flyout::set_live_hud_flyout_layout(
        ctx,
        super::picker_flyout::LiveHudFlyoutLayout {
            frame_nr: ctx.cumulative_pass_nr(),
            ..Default::default()
        },
    );

    if state.dock.right_dock_open {
        if active_right_tab == RightDockTab::Scene {
            docks::draw_right_scene_cards(ctx, &right_slots, state, data, commands, &mut rects);
        } else {
            rects.right_panel = docks::draw_right_auxiliary_panel(
                ctx,
                &right_slots,
                active_right_tab,
                state,
                data,
                commands,
                docks::RightAuxDrawers {
                    draw_render: Box::new(draw_render_tab),
                    draw_debug: draw_debug_tab,
                },
            );
            if active_right_tab == RightDockTab::Atmosphere && show_inspector {
                let insp_max = right_slots.inspector_max_rect.map(|fallback| {
                    if let Some(panel) = rects.right_panel {
                        let top = panel.bottom() + HUD_CARD_GAP;
                        let max_h = (screen.bottom() - top - HUD_BOTTOM_MARGIN).max(160.0);
                        Rect::from_min_size(
                            egui::Pos2::new(fallback.left(), top),
                            egui::Vec2::new(fallback.width(), max_h),
                        )
                    } else {
                        fallback
                    }
                });
                if let Some(max_rect) = insp_max {
                    rects.inspector_card = Some(docks::draw_right_inspector_card(
                        ctx, max_rect, state, data, commands,
                    ));
                }
            }
        }
    }

    let active_bottom_overlay_id = state.dock.bottom_dock_open.then(|| {
        egui::Id::new(if state.dock.bottom_tab == BottomDockTab::Fixtures {
            "mp_hud_bottom_overlay_fixtures"
        } else {
            "mp_hud_bottom_overlay"
        })
    });
    super::picker_flyout::set_live_hud_flyout_layout(
        ctx,
        super::picker_flyout::LiveHudFlyoutLayout {
            frame_nr: ctx.cumulative_pass_nr(),
            outliner_card: rects.outliner_card,
            inspector_card: rects.inspector_card,
            right_panel: rects.right_panel,
            active_bottom_overlay_id,
        },
    );

    let actual_right_hud_bottom = rects
        .inspector_card
        .or(rects.outliner_card)
        .or(rects.right_panel)
        .map_or(utility_strip.bottom(), |r| r.bottom());

    if state.dock.bottom_dock_open {
        let layout = layout_solver::BottomOverlayInputs {
            screen,
            top_left_pill,
            category_rail,
            utility_strip,
            right_card_left: right_slots.right_card_left,
            actual_right_hud_bottom,
            right_dock_open: state.dock.right_dock_open,
        };
        let rendered = if state.dock.bottom_tab == BottomDockTab::Fixtures {
            let geom = layout_solver::compute_fixtures_overlay_geom(&layout);
            docks::draw_fixtures_bottom_overlay(ctx, geom, state, data, commands)
        } else {
            let overlay_rect = layout_solver::compute_bottom_overlay_rect(&layout);
            docks::draw_bottom_overlay(ctx, overlay_rect, state, data, commands)
        };
        rects.bottom_overlay = Some(rendered);
    }

    rects
}

/// Panel header with a trailing close button; `close_tip` says what the
/// button (and Esc) actually does for this panel.
pub(super) fn draw_hud_header_shell(
    ui: &mut egui::Ui,
    close_tip: &str,
    add_left: impl FnOnce(&mut egui::Ui),
) -> bool {
    let mut close_clicked = false;
    egui::Sides::new().show(ui, add_left, |ui| {
        if theme::icon_btn(ui, IconKind::Close, ButtonTone::Ghost, true, close_tip).clicked() {
            close_clicked = true;
        }
    });
    theme::hairline(ui);
    close_clicked
}

pub(super) fn overlay_panel_frame_with_opacity(opacity: f32) -> Frame {
    theme::overlay_frame_with_opacity(opacity)
}
