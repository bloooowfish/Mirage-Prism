use egui::{Pos2, Rect, Vec2};

use super::super::{EditorUiState, RightDockTab, panel_font_size_px};
use super::{HUD_BOTTOM_MARGIN, HUD_CARD_GAP, HUD_EDGE_MARGIN, OVERLAY_GAP};

#[derive(Clone, Copy, Debug)]
pub(super) struct RightHudSlots {
    pub right_card_left: f32,
    pub outliner_rect: Option<Rect>,
    pub inspector_max_rect: Option<Rect>,
    pub right_panel_rect: Option<Rect>,
}

pub(super) fn compute_right_hud_slots(
    screen: Rect,
    top_y: f32,
    state: &EditorUiState,
    active_right_tab: RightDockTab,
    show_inspector: bool,
) -> RightHudSlots {
    let screen_w = screen.width().max(320.0);
    let screen_h = screen.height().max(320.0);
    let panel_px = panel_font_size_px(state.prefs.font_size_px);
    let right_w = (272.0 * panel_px / 12.0)
        .round()
        .clamp(256.0, 340.0)
        .min((screen_w - 140.0).max(200.0));
    let right_edge = screen.right() - HUD_EDGE_MARGIN;
    let right_card_left = (right_edge - right_w).max(screen.left() + 60.0);

    if !state.dock.right_dock_open {
        return RightHudSlots {
            right_card_left,
            outliner_rect: None,
            inspector_max_rect: None,
            right_panel_rect: None,
        };
    }

    if active_right_tab != RightDockTab::Scene {
        let avail_h = (screen.bottom() - top_y - HUD_BOTTOM_MARGIN).max(160.0);
        if active_right_tab == RightDockTab::Atmosphere && show_inspector {
            let max_top_h = (avail_h - 160.0 - HUD_CARD_GAP).max(150.0);
            let top_h = (screen_h * 0.48).clamp(220.0, 364.0).min(max_top_h);
            let panel_rect =
                Rect::from_min_size(Pos2::new(right_card_left, top_y), Vec2::new(right_w, top_h));
            let insp_top = panel_rect.bottom() + HUD_CARD_GAP;
            let insp_max_h = (screen.bottom() - insp_top - HUD_BOTTOM_MARGIN).max(160.0);
            let insp_max_rect = Rect::from_min_size(
                Pos2::new(right_card_left, insp_top),
                Vec2::new(right_w, insp_max_h),
            );
            return RightHudSlots {
                right_card_left,
                outliner_rect: None,
                inspector_max_rect: Some(insp_max_rect),
                right_panel_rect: Some(panel_rect),
            };
        }
        let panel_rect = Rect::from_min_size(
            Pos2::new(right_card_left, top_y),
            Vec2::new(right_w, avail_h),
        );
        return RightHudSlots {
            right_card_left,
            outliner_rect: None,
            inspector_max_rect: None,
            right_panel_rect: Some(panel_rect),
        };
    }

    let avail_h = (screen.bottom() - top_y - HUD_BOTTOM_MARGIN).max(140.0);
    let max_out_h = (avail_h - 160.0 - HUD_CARD_GAP).max(150.0);
    let out_h = (screen_h * 0.48).clamp(220.0, 364.0).min(max_out_h);
    let out_rect =
        Rect::from_min_size(Pos2::new(right_card_left, top_y), Vec2::new(right_w, out_h));
    let inspector_max_rect = show_inspector.then(|| {
        let insp_top = out_rect.bottom() + HUD_CARD_GAP;
        let insp_max_h = (screen.bottom() - insp_top - HUD_BOTTOM_MARGIN).max(160.0);
        Rect::from_min_size(
            Pos2::new(right_card_left, insp_top),
            Vec2::new(right_w, insp_max_h),
        )
    });
    RightHudSlots {
        right_card_left,
        outliner_rect: Some(out_rect),
        inspector_max_rect,
        right_panel_rect: None,
    }
}

#[derive(Clone, Copy)]
pub(super) struct BottomOverlayInputs {
    pub screen: Rect,
    pub top_left_pill: Rect,
    pub category_rail: Rect,
    pub utility_strip: Rect,
    pub right_card_left: f32,
    pub actual_right_hud_bottom: f32,
    pub right_dock_open: bool,
}

#[derive(Clone, Copy)]
pub(super) struct AutoHeightBottomGeom {
    pub left: f32,
    pub bottom: f32,
    pub width: f32,
    pub max_outer_h: f32,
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

pub(super) fn compute_bottom_overlay_rect(inputs: &BottomOverlayInputs) -> Rect {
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

pub(super) fn compute_fixtures_overlay_geom(inputs: &BottomOverlayInputs) -> AutoHeightBottomGeom {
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
