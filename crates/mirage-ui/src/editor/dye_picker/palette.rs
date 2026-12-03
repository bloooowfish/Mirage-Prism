use egui::{Color32, CornerRadius, Pos2, Rect, RichText, Stroke, Vec2};

use crate::catalog::HousingCatalog;
use crate::catalog::search::fold_text;
use crate::catalog::types::StainEntry;
use crate::i18n::UiLanguage;

use super::super::icons::{IconKind, paint_icon};
use super::super::picker_flyout::draw_flyout_search_box;
use super::super::theme;
use super::cache::{DyePaletteGroups, SHADE_ORDER, cached_dye_palette_groups};
use super::{active_body_font_size, shade_group_label_for, stain_color32, stain_display_name_cow};

pub(super) const SWATCH_COLS: usize = 8;
pub(super) const SWATCH_TO_SCROLL_GAP: f32 = 10.0;

#[derive(Default)]
pub(super) struct PaletteOutcome {
    pub picked: Option<u8>,
    pub right_clicked: Option<(u8, Pos2)>,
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

pub(super) struct DyePaletteViewSpec {
    pub current_stain: u8,
    pub suppress_instant_tip: bool,
    pub swatch_size: f32,
    pub lang: UiLanguage,
    pub scroll_max_h: f32,
}

struct SwatchGridCtx<'a> {
    current_stain: u8,
    favorite_stains: &'a [u8],
    suppress_instant_tip: bool,
    swatch_size: f32,
    lang: UiLanguage,
}

pub(super) fn draw_dye_palette_contents(
    ui: &mut egui::Ui,
    catalog: Option<&HousingCatalog>,
    search: &mut String,
    favorite_stains: &[u8],
    view: &DyePaletteViewSpec,
) -> PaletteOutcome {
    let lang = view.lang;
    let mut outcome = PaletteOutcome::default();
    draw_flyout_search_box(
        ui,
        search,
        lang.t("dye.search_hint"),
        lang.t("dye.clear_search"),
    );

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

pub(super) fn paint_swatch_box(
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
