use egui::{CornerRadius, Frame, Margin, Pos2, Rect, Stroke, Vec2};

use mirage_housing::editor::modes::{GhostState, WorkspaceMode};

use super::command::{CatalogCmd, EditorUiCommand, PresetCmd, WorkspaceCmd};
use super::icons::IconKind;
use super::state::{EditorUiState, RecoveryPromptState};
use super::style::{apply_font_size_to_context, pill_frame, rgba_glass, top_bar_height};
use super::theme::{
    self, ButtonTone, GLASS_ACCENT, GLASS_AMBER, GLASS_BORDER, GLASS_BTN_BG, GLASS_BTN_STROKE,
    GLASS_DANGER, GLASS_TEXT,
};
use super::{EditorUiContext, floating_hud, relative_age_text};
use crate::housing_scene::ids::ZoneScope;
use crate::i18n::UiLanguage;
use mirage_housing::editor::transforms::SnapSettings;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatusToast<'a> {
    pub message: &'a str,
    pub is_warning: bool,
}

#[derive(Clone, Copy, Debug)]
pub enum PlacementHint<'a> {
    Furniture {
        scope: ZoneScope,
        catalog_id: u16,
    },
    Design {
        id: &'a str,
        name: &'a str,
        count: usize,
    },
}

pub(crate) fn draw_viewport_overlays(
    ctx: &egui::Context,
    viewport_rect: Rect,
    hud: &floating_hud::FloatingHudRects,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    if let Some(recovery) = state.modals.recovery_prompt.clone() {
        draw_recovery_banner(ctx, viewport_rect, hud, &recovery, state, commands);
    } else if state.prefs.show_controls_hint && data.active_ghost.is_none() {
        super::coach_card::draw_coach_card(ctx, viewport_rect, hud, state, commands);
    }
    if let Some(ghost) = data.active_ghost {
        draw_ghost_hint_pill(ctx, viewport_rect, hud, ghost, state, data, commands);
    }
    if let Some(toast) = data.status_toast
        && !toast.message.is_empty()
    {
        draw_status_toast(ctx, viewport_rect, hud, toast, state, commands);
    }
}

fn draw_recovery_banner(
    ctx: &egui::Context,
    viewport_rect: Rect,
    hud: &floating_hud::FloatingHudRects,
    recovery: &RecoveryPromptState,
    state: &mut EditorUiState,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.prefs.ui_lang;
    let min_top = viewport_rect.top() + top_bar_height(state.prefs.font_size_px).max(46.0) + 10.0;
    let strip_clear = hud
        .utility_strip
        .map_or(min_top, |r| (r.bottom() + 6.0).max(min_top));
    let pill_clear = hud
        .top_left_pill
        .map_or(strip_clear, |r| (r.bottom() + 6.0).max(strip_clear));
    let pos = Pos2::new(viewport_rect.center().x, pill_clear);
    let banner_text = recovery_banner_text(lang, recovery);
    egui::Area::new(egui::Id::new("mp_recovery_banner"))
        .pivot(egui::Align2::CENTER_TOP)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            pill_frame(GLASS_AMBER).show(ui, |ui| {
                ui.horizontal(|ui| {
                    if state.modals.recovery_discard_confirm {
                        draw_recovery_discard_confirm(ui, recovery, state, commands);
                        return;
                    }
                    ui.colored_label(GLASS_AMBER, banner_text);
                    if ui
                        .small_button(lang.t("editor_ui.recovery.restore"))
                        .clicked()
                    {
                        commands
                            .push(PresetCmd::RestoreRecovery(recovery.preset_id.clone()).into());
                    }
                    if ui
                        .small_button(lang.t("editor_ui.recovery.discard"))
                        .on_hover_text(lang.t("editor_ui.recovery.discard_tip"))
                        .clicked()
                    {
                        state.modals.recovery_discard_confirm = true;
                    }
                });
            });
        });
}

fn recovery_banner_text(lang: UiLanguage, recovery: &RecoveryPromptState) -> String {
    let now_unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let age = relative_age_text(lang, now_unix.saturating_sub(recovery.autosaved_at_unix));
    lang.tf(
        "editor_ui.recovery.banner",
        &[
            ("name", &recovery.preset_name),
            ("count", &recovery.object_count.to_string()),
            ("age", &age),
        ],
    )
}

/// Second step of "Discard": the recovery snapshot is deleted from disk, so
/// the banner asks once more instead of acting on the first click.
fn draw_recovery_discard_confirm(
    ui: &mut egui::Ui,
    recovery: &RecoveryPromptState,
    state: &mut EditorUiState,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.prefs.ui_lang;
    ui.colored_label(
        GLASS_DANGER,
        lang.t("editor_ui.recovery.discard_confirm_prompt"),
    );
    if ui
        .small_button(lang.t("editor_ui.recovery.discard_confirm"))
        .clicked()
    {
        state.modals.recovery_discard_confirm = false;
        commands.push(PresetCmd::DiscardRecovery(recovery.preset_id.clone()).into());
    }
    if ui.small_button(lang.t("editor_ui.cancel")).clicked() {
        state.modals.recovery_discard_confirm = false;
    }
}

fn draw_ghost_hint_pill(
    ctx: &egui::Context,
    viewport_rect: Rect,
    hud: &floating_hud::FloatingHudRects,
    ghost: GhostState,
    state: &EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.prefs.ui_lang;
    let kb = &state.prefs.keybinds;
    let placing_text = if let Some(PlacementHint::Design { name, count, .. }) = data.placement_hint
    {
        let count_str = count.to_string();
        lang.tf(
            "editor_ui.ghost.placing_design",
            &[("name", name), ("count", &count_str)],
        )
    } else {
        let item_name = data
            .placement_hint
            .and_then(|hint| {
                let PlacementHint::Furniture { scope, catalog_id } = hint else {
                    return None;
                };
                data.catalog?.furniture_by_catalog(scope, catalog_id)
            })
            .map(|e| e.name.as_str())
            .unwrap_or_else(|| lang.t("editor_ui.item_fallback"));
        lang.tf("editor_ui.ghost.placing_item", &[("name", item_name)])
    };
    let surface_snap_on = !data.snap.free_float;
    let snap_btn_label = if surface_snap_on {
        lang.t("editor_ui.ghost.surface_snap")
    } else {
        lang.t("editor_ui.ghost.free_float")
    };
    let float_key = kb.label(crate::keybinds::ShortcutAction::ToggleFreeFloat);
    let snap_btn_tip = if float_key.is_empty() {
        lang.t("editor_ui.ghost.snap_mode_tip").to_owned()
    } else {
        lang.tf("editor_ui.ghost.snap_mode_tip_key", &[("key", &float_key)])
    };
    let yaw_str = format!("{:.0}", ghost.yaw_rad.to_degrees());
    let height_str = format!("{:.2}", ghost.elev_y);
    let metrics_text = lang.tf(
        "editor_ui.ghost.metrics",
        &[("yaw", &yaw_str), ("height", &height_str)],
    );
    let rot_key = kb.label(crate::keybinds::ShortcutAction::RotateCw);
    let controls_hint = if rot_key.is_empty() {
        lang.t("editor_ui.ghost.controls_hint").to_owned()
    } else {
        lang.tf("editor_ui.ghost.controls_hint_key", &[("key", &rot_key)])
    };
    let bottom_y = hud
        .bottom_overlay
        .map_or(viewport_rect.bottom() - 14.0, |r| r.top() - 10.0);
    let pos = Pos2::new(viewport_rect.center().x, bottom_y);
    egui::Area::new(egui::Id::new("mp_ghost_hint_pill"))
        .pivot(egui::Align2::CENTER_BOTTOM)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            pill_frame(GLASS_ACCENT).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.colored_label(GLASS_ACCENT, placing_text);
                    ui.separator();
                    let snap_btn = egui::Button::new(
                        egui::RichText::new(snap_btn_label).small().strong().color(
                            if surface_snap_on {
                                GLASS_ACCENT
                            } else {
                                GLASS_AMBER
                            },
                        ),
                    )
                    .fill(if surface_snap_on {
                        theme::GLASS_ACCENT_TINT
                    } else {
                        rgba_glass(68, 52, 24, 210)
                    })
                    .stroke(Stroke::NONE)
                    .corner_radius(CornerRadius::same(theme::radius::CTRL))
                    .small();
                    if ui.add(snap_btn).on_hover_text(snap_btn_tip).clicked() {
                        commands.push(
                            WorkspaceCmd::SetSnapSettings(SnapSettings {
                                free_float: !data.snap.free_float,
                                ..data.snap
                            })
                            .into(),
                        );
                    }
                    ui.small(metrics_text);
                    ui.separator();
                    ui.small(controls_hint);
                    if ui.small_button(lang.t("editor_ui.cancel")).clicked() {
                        commands.push(CatalogCmd::CancelPlacementGhost.into());
                    }
                });
            });
        });
}

pub(crate) fn draw_view_mode_overlay(
    ctx: &egui::Context,
    viewport_rect: Rect,
    state: &EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let has_toast = data
        .status_toast
        .is_some_and(|toast| !toast.message.is_empty());
    let hot_zone = Rect::from_min_size(
        Pos2::new(
            (viewport_rect.right() - 140.0).max(viewport_rect.left()),
            viewport_rect.top(),
        ),
        Vec2::new(140.0, 52.0),
    );
    let hover_corner = ctx
        .input(|i| i.pointer.hover_pos())
        .is_some_and(|pos| hot_zone.contains(pos));
    if !has_toast && !hover_corner {
        return;
    }

    crate::ui::ensure_editor_visuals(ctx);
    apply_font_size_to_context(ctx, state.prefs.font_size_px);

    if let Some(toast) = data.status_toast
        && !toast.message.is_empty()
    {
        draw_status_toast(
            ctx,
            viewport_rect,
            &floating_hud::FloatingHudRects::default(),
            toast,
            state,
            commands,
        );
    }

    if hover_corner {
        let lang = state.prefs.ui_lang;
        let label = lang.t("editor_ui.view_mode.show_hud");
        let ui_key = state
            .prefs
            .keybinds
            .label(crate::keybinds::ShortcutAction::ToggleUiMode);
        let tip = if ui_key.is_empty() {
            lang.t("editor_ui.view_mode.restore_hud_tip").to_owned()
        } else {
            lang.tf(
                "editor_ui.view_mode.restore_hud_tip_key",
                &[("key", &ui_key)],
            )
        };
        let pos = Pos2::new(viewport_rect.right() - 10.0, viewport_rect.top() + 10.0);
        egui::Area::new(egui::Id::new("mp_view_restore_hud"))
            .pivot(egui::Align2::RIGHT_TOP)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                pill_frame(GLASS_BORDER).show(ui, |ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                egui::RichText::new(label)
                                    .small()
                                    .strong()
                                    .color(GLASS_TEXT),
                            )
                            .fill(GLASS_BTN_BG)
                            .stroke(Stroke::new(1.0, GLASS_BTN_STROKE))
                            .corner_radius(CornerRadius::same(theme::radius::CTRL)),
                        )
                        .on_hover_text(tip)
                        .clicked()
                    {
                        commands.push(WorkspaceCmd::SetWorkspaceMode(WorkspaceMode::Edit).into());
                    }
                });
            });
    }
}

fn draw_status_toast(
    ctx: &egui::Context,
    viewport_rect: Rect,
    hud: &floating_hud::FloatingHudRects,
    toast: StatusToast<'_>,
    state: &EditorUiState,
    commands: &mut Vec<EditorUiCommand>,
) {
    let left_floor = hud
        .category_rail
        .map_or(viewport_rect.left() + 14.0, |r| r.right() + 12.0);
    let anchor_y = hud
        .bottom_overlay
        .map_or(viewport_rect.bottom() - 14.0, |r| r.top() - 10.0);
    let right_obstacle = hud
        .inspector_card
        .or(hud.right_panel)
        .or(hud.outliner_card)
        .filter(|r| r.bottom() + 8.0 > anchor_y - 36.0)
        .map_or(viewport_rect.right() - 14.0, |r| r.left() - 12.0);
    let anchor_x = right_obstacle.max(left_floor + 120.0);
    let (frame, text_color) = if toast.is_warning {
        let warn_frame = Frame::new()
            .fill(theme::GLASS_DANGER_BG)
            .stroke(Stroke::new(1.2, GLASS_DANGER))
            .corner_radius(CornerRadius::same(theme::radius::CARD))
            .inner_margin(Margin::symmetric(theme::sp::L as i8, theme::sp::M as i8));
        (warn_frame, theme::GLASS_DANGER_TEXT)
    } else {
        (pill_frame(theme::GLASS_HAIRLINE), GLASS_TEXT)
    };
    let avail_w = (anchor_x - left_floor).max(160.0);
    let max_toast_w = avail_w.min(620.0);
    let pad_x = f32::from(frame.inner_margin.left)
        + f32::from(frame.inner_margin.right)
        + frame.stroke.width * 2.0;
    let pad_y = f32::from(frame.inner_margin.top)
        + f32::from(frame.inner_margin.bottom)
        + frame.stroke.width * 2.0;
    // Warnings stay up longer and may hide what is behind them, so they get a
    // close button; reserve its width so the text never runs under it.
    let close_w = if toast.is_warning {
        ctx.style().spacing.interact_size.y.clamp(18.0, 24.0) + theme::sp::S
    } else {
        0.0
    };
    let max_text_w = (max_toast_w - pad_x - close_w).max(120.0);
    let font_id = ctx
        .style()
        .text_styles
        .get(&egui::TextStyle::Body)
        .cloned()
        .unwrap_or_default();
    let galley = ctx.fonts(|f| f.layout(toast.message.to_owned(), font_id, text_color, max_text_w));
    let toast_w = (galley.size().x + pad_x + close_w).min(max_toast_w);
    let toast_h = galley.size().y + pad_y;
    let pos = Pos2::new(
        (anchor_x - toast_w).max(left_floor),
        (anchor_y - toast_h).max(viewport_rect.top() + 8.0),
    );
    egui::Area::new(egui::Id::new("mp_status_toast"))
        .pivot(egui::Align2::LEFT_TOP)
        .fixed_pos(pos)
        .constrain_to(viewport_rect)
        .interactable(toast.is_warning)
        .show(ctx, |ui| {
            frame.show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    ui.add(egui::Label::new(galley).selectable(false));
                    if toast.is_warning
                        && theme::icon_btn(
                            ui,
                            IconKind::Close,
                            ButtonTone::Ghost,
                            true,
                            state.prefs.ui_lang.t("editor_ui.toast_dismiss"),
                        )
                        .clicked()
                    {
                        commands.push(WorkspaceCmd::DismissToast.into());
                    }
                });
            });
        });
}
