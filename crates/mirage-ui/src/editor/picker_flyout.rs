use egui::{Align2, Color32, CornerRadius, Margin, Pos2, Rect, RichText, TextStyle, Vec2};

use crate::i18n::UiLanguage;

use super::icons::IconKind;
use super::theme::{self, ButtonTone};
use super::{EditorUiContext, paint_icon_tile};

pub(crate) const PICKER_ROW_SCROLL_GAP: f32 = 6.0;
const FLYOUT_CHROME_H: f32 = 132.0;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct LiveHudFlyoutLayout {
    pub frame_nr: u64,
    pub outliner_card: Option<Rect>,
    pub inspector_card: Option<Rect>,
    pub right_panel: Option<Rect>,
    pub active_bottom_overlay_id: Option<egui::Id>,
}

fn live_hud_layout_id() -> egui::Id {
    egui::Id::new("mp_live_hud_flyout_layout")
}

pub(crate) fn set_live_hud_flyout_layout(ctx: &egui::Context, layout: LiveHudFlyoutLayout) {
    ctx.data_mut(|d| d.insert_temp(live_hud_layout_id(), layout));
}

fn live_hud_flyout_layout(ctx: &egui::Context) -> Option<LiveHudFlyoutLayout> {
    let frame_nr = ctx.cumulative_pass_nr();
    ctx.data(|d| d.get_temp::<LiveHudFlyoutLayout>(live_hud_layout_id()))
        .filter(|l| l.frame_nr == frame_nr)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FlyoutAnchor {
    InspectorLeft,
    BesideBottomOverlay,
}

pub(crate) struct FlyoutSpec<'a> {
    pub popup_id: egui::Id,
    pub title: &'a str,
    pub anchor: FlyoutAnchor,
    pub inner_width: f32,
    pub font_size_px: f32,
    pub lang: UiLanguage,
    pub just_opened: bool,
}

pub(crate) struct PickerListRow<'a> {
    pub row_h: f32,
    pub icon_side: f32,
    pub icon_id: u32,
    pub label: &'a str,
    pub tooltip: &'a str,
    pub selected: bool,
}

pub(crate) fn compute_inspector_left_placement(
    ui: &egui::Ui,
    trigger_rect: Rect,
    outer_w: f32,
) -> (Pos2, Align2, f32) {
    let screen = ui.ctx().screen_rect();
    let edge = 8.0_f32;
    let gap = 8.0_f32;
    let min_top = screen.top() + 48.0;
    let live_insp = live_hud_flyout_layout(ui.ctx()).and_then(|_| {
        ui.ctx()
            .memory(|m| m.area_rect(egui::Id::new("mp_hud_inspector_card")))
    });
    let insp = live_insp.unwrap_or(trigger_rect);
    let max_bottom = (screen.bottom() - edge).max(min_top + 180.0);
    let flyout_right =
        (insp.left() - gap).max((screen.left() + edge + outer_w).min(screen.right() - edge));
    let flyout_bottom = insp.bottom().max(min_top + 320.0).min(max_bottom);
    let avail_h = (flyout_bottom - min_top).max(180.0);
    let scroll_max_h = (avail_h - FLYOUT_CHROME_H).clamp(140.0, 360.0);
    (
        Pos2::new(flyout_right, flyout_bottom),
        Align2::RIGHT_BOTTOM,
        scroll_max_h,
    )
}

pub(crate) fn compute_bottom_overlay_flyout_placement(
    ui: &egui::Ui,
    trigger_rect: Rect,
    outer_w: f32,
) -> (Pos2, Align2, f32) {
    let screen = ui.ctx().screen_rect();
    let edge = 8.0_f32;
    let gap = 8.0_f32;
    let min_top = screen.top() + 48.0;

    if let Some(live) = live_hud_flyout_layout(ui.ctx())
        && let Some(overlay_id) = live.active_bottom_overlay_id
        && let Some(panel) = ui.ctx().memory(|m| m.area_rect(overlay_id))
        && panel.contains(trigger_rect.center())
    {
        let right_x = panel.right() + gap;
        let right_blocker = live.inspector_card.or(live.right_panel);
        let right_limit = right_blocker.map_or(screen.right() - edge, |r| {
            (r.left() - gap).min(screen.right() - edge)
        });

        let top_blocker = [live.outliner_card, live.right_panel]
            .into_iter()
            .flatten()
            .filter(|r| r.right() > right_x && r.left() < right_x + outer_w)
            .map(|r| r.bottom() + gap)
            .fold(min_top, f32::max);

        let avail_right_h = panel.bottom() - top_blocker;
        if right_x + outer_w <= right_limit && avail_right_h >= 220.0 {
            let scroll_max_h = (avail_right_h - FLYOUT_CHROME_H).clamp(96.0, 340.0);
            return (
                Pos2::new(right_x, panel.bottom()),
                Align2::LEFT_BOTTOM,
                scroll_max_h,
            );
        }

        let bottom_y = (panel.top() - gap).max(min_top + 180.0);
        let above_right_limit = [live.outliner_card, live.inspector_card, live.right_panel]
            .into_iter()
            .flatten()
            .filter(|r| r.top() < bottom_y)
            .map(|r| r.left() - gap)
            .fold(screen.right() - edge, f32::min);
        let max_x = (above_right_limit - outer_w).max(screen.left() + edge);
        let x = trigger_rect.left().clamp(screen.left() + edge, max_x);
        let avail_h = (bottom_y - min_top).max(160.0);
        let scroll_max_h = (avail_h - FLYOUT_CHROME_H).clamp(96.0, 320.0);
        return (Pos2::new(x, bottom_y), Align2::LEFT_BOTTOM, scroll_max_h);
    }

    let x = trigger_rect.left().clamp(
        screen.left() + edge,
        (screen.right() - outer_w - edge).max(screen.left() + edge),
    );
    let space_below = (screen.bottom() - edge - trigger_rect.bottom()).max(0.0);
    let space_above = (trigger_rect.top() - (screen.top() + edge)).max(0.0);
    if space_below < 260.0 && space_above > space_below {
        let scroll_max_h = (space_above - FLYOUT_CHROME_H).clamp(96.0, 300.0);
        (
            Pos2::new(x, trigger_rect.top() - 4.0),
            Align2::LEFT_BOTTOM,
            scroll_max_h,
        )
    } else {
        let scroll_max_h = (space_below - FLYOUT_CHROME_H).clamp(96.0, 300.0);
        (
            Pos2::new(x, trigger_rect.bottom() + 4.0),
            Align2::LEFT_TOP,
            scroll_max_h,
        )
    }
}

fn compute_flyout_placement(
    ui: &egui::Ui,
    trigger_rect: Rect,
    anchor: FlyoutAnchor,
    inner_w: f32,
) -> (Pos2, Align2, f32) {
    let outer_w = inner_w + theme::sp::L * 2.0;
    if anchor == FlyoutAnchor::InspectorLeft {
        return compute_inspector_left_placement(ui, trigger_rect, outer_w);
    }
    compute_bottom_overlay_flyout_placement(ui, trigger_rect, outer_w)
}

pub(crate) fn draw_picker_flyout_header(ui: &mut egui::Ui, title: &str, lang: UiLanguage) -> bool {
    let mut close = false;
    egui::Sides::new().show(
        ui,
        |ui| {
            ui.label(
                RichText::new(title)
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

pub(crate) fn show_picker_flyout<R>(
    ui: &mut egui::Ui,
    trigger_resp: &egui::Response,
    spec: &FlyoutSpec<'_>,
    add_contents: impl FnOnce(&mut egui::Ui, f32) -> R,
) -> Option<R> {
    if !ui.memory(|m| m.is_popup_open(spec.popup_id)) {
        return None;
    }
    if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        ui.memory_mut(|m| m.close_popup());
        return None;
    }

    let (pos, pivot, scroll_max_h) =
        compute_flyout_placement(ui, trigger_resp.rect, spec.anchor, spec.inner_width);
    let mut close_requested = false;
    let mut result = None;

    let area_resp = egui::Area::new(spec.popup_id)
        .order(egui::Order::Foreground)
        .fixed_pos(pos)
        .pivot(pivot)
        .constrain(true)
        .interactable(true)
        .show(ui.ctx(), |area_ui| {
            egui::Frame::popup(area_ui.style())
                .inner_margin(Margin::same(theme::sp::L as i8))
                .show(area_ui, |ui| {
                    super::apply_panel_compact_style(ui.style_mut(), spec.font_size_px);
                    ui.set_width(spec.inner_width);
                    ui.set_min_width(spec.inner_width);
                    ui.set_max_width(spec.inner_width);
                    if draw_picker_flyout_header(ui, spec.title, spec.lang) {
                        close_requested = true;
                    }
                    result = Some(add_contents(ui, scroll_max_h));
                });
        });

    if close_requested
        || (!spec.just_opened
            && area_resp.response.clicked_elsewhere()
            && trigger_resp.clicked_elsewhere())
    {
        ui.memory_mut(|m| m.close_popup());
    }
    result
}

pub(crate) fn draw_flyout_search_box(
    ui: &mut egui::Ui,
    search: &mut String,
    hint: &str,
    clear_tip: &str,
) {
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
                    .hint_text(hint)
                    .desired_width(search_w),
            );
        });
        if !search.is_empty()
            && theme::icon_btn(ui, IconKind::Close, ButtonTone::Ghost, true, clear_tip).clicked()
        {
            search.clear();
        }
    });
    ui.add_space(theme::sp::S);
}

pub(crate) fn draw_picker_list_row(
    ui: &mut egui::Ui,
    data: &mut EditorUiContext<'_>,
    row: PickerListRow<'_>,
) -> bool {
    let row_w = (ui.available_width() - PICKER_ROW_SCROLL_GAP).max(40.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(row_w, row.row_h), egui::Sense::click());
    let bg = if row.selected && resp.hovered() {
        theme::GLASS_ACCENT_TINT_HOVER
    } else if row.selected {
        theme::GLASS_ACCENT_TINT
    } else if resp.hovered() {
        theme::GLASS_FILL_HOVER
    } else {
        Color32::TRANSPARENT
    };
    if bg != Color32::TRANSPARENT {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(theme::radius::CTRL), bg);
    }

    let icon_rect = Rect::from_center_size(
        Pos2::new(rect.left() + 4.0 + row.icon_side * 0.5, rect.center().y),
        Vec2::splat(row.icon_side),
    );
    paint_icon_tile(
        ui.painter(),
        data.icon_atlas,
        data.icon_atlas_texture_id,
        data.frame_index,
        row.icon_id,
        icon_rect,
    );

    let text_left = icon_rect.right() + 6.0;
    let text_clip = Rect::from_min_max(
        Pos2::new(text_left, rect.top()),
        Pos2::new((rect.right() - 6.0).max(text_left), rect.bottom()),
    );
    let fg = if resp.hovered() {
        Color32::WHITE
    } else {
        theme::GLASS_TEXT
    };
    let font = theme::text_style_font(ui, TextStyle::Body);
    let painter = ui.painter();
    let galley = painter.layout_no_wrap(row.label.to_owned(), font, fg);
    let text_pos = Pos2::new(text_left, rect.center().y - galley.size().y * 0.5);
    painter
        .with_clip_rect(text_clip)
        .galley(text_pos, galley, fg);

    if !row.tooltip.is_empty() {
        resp.on_hover_text(row.tooltip).clicked()
    } else {
        resp.clicked()
    }
}
