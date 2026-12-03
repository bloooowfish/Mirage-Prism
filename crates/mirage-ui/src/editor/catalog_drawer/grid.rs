use egui::{Color32, CornerRadius, Pos2, Rect, RichText, Vec2};

use crate::catalog::HousingCatalog;
use crate::catalog::types::{FurnitureEntry, SpecialBehavior};
use crate::housing_scene::ids::ZoneScope;
use crate::i18n::{UiLanguage, placement_filter_label as i18n_placement_filter_label};

use super::super::icons::{IconKind, paint_icon};
use super::super::theme::{self, Thumb};
use super::super::ui_prefs::FurnitureFavorite;
use super::super::{
    CatalogCmd, EditorUiCommand, EditorUiContext, EditorUiState, clamp_font_size,
    panel_font_size_px, rgba_glass, small_font_size,
};
use super::{
    CATALOG_GRID_SPACING, CatalogTileAction, CatalogTileFlags, catalog_grid_columns,
    catalog_grid_tile_height,
};

pub(super) fn draw_catalog_grid(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    catalog: &HousingCatalog,
    active_ghost_id: Option<u16>,
    commands: &mut Vec<EditorUiCommand>,
) -> Option<(u16, Pos2)> {
    draw_catalog_grid_entries(
        ui,
        state,
        data,
        &catalog.furniture,
        active_ghost_id,
        commands,
    )
}

pub(crate) fn draw_catalog_grid_entries(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    entries: &[FurnitureEntry],
    active_ghost_id: Option<u16>,
    commands: &mut Vec<EditorUiCommand>,
) -> Option<(u16, Pos2)> {
    let lang = state.prefs.ui_lang;
    let panel_px = panel_font_size_px(state.prefs.font_size_px);
    let spacing = CATALOG_GRID_SPACING;
    let font_size = clamp_font_size(panel_px);
    let content_avail_w = (ui.available_width() - theme::SCROLL_BAR_TOTAL_W).max(120.0);
    let (cols, tile_w) = catalog_grid_columns(content_avail_w, font_size);
    let tile_h = catalog_grid_tile_height(tile_w, font_size);
    let tile_size = Vec2::new(tile_w, tile_h);
    let total = state.catalog.cached_indices.len();
    let row_count = total.div_ceil(cols);
    if state.catalog.cached_fav_entries != state.prefs.favorite_furniture.entries {
        state.catalog.cached_fav_entries = state.prefs.favorite_furniture.entries.clone();
        state.catalog.cached_fav_set = state.catalog.cached_fav_entries.iter().copied().collect();
    }
    let fav_set = std::mem::take(&mut state.catalog.cached_fav_set);
    let mut right_clicked = None;
    let mut armed_click = false;

    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = spacing;
        theme::VScroll::new("mp_catalog_grid_scroll")
            .auto_shrink([false, false])
            .show_rows(ui, tile_h, row_count, |ui, row_range| {
                for row in row_range {
                    ui.allocate_ui_with_layout(
                        Vec2::new(ui.available_width(), tile_h),
                        egui::Layout::left_to_right(egui::Align::Min),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = spacing;
                            let start = row * cols;
                            let end = (start + cols).min(total);
                            for &entry_idx in &state.catalog.cached_indices[start..end] {
                                let entry = &entries[entry_idx];
                                let flags = CatalogTileFlags {
                                    armed: active_ghost_id == Some(entry.catalog_id),
                                    favorite: fav_set.contains(&FurnitureFavorite {
                                        scope: entry.domain,
                                        catalog_id: entry.catalog_id,
                                    }),
                                };
                                let act = draw_grid_tile(
                                    ui, data, entry, tile_size, flags, font_size, lang,
                                );
                                if act.clicked {
                                    commands.push(
                                        CatalogCmd::ArmPlacementGhost {
                                            scope: entry.domain,
                                            catalog_id: entry.catalog_id,
                                            item_id: entry.item_id,
                                        }
                                        .into(),
                                    );
                                    armed_click = true;
                                }
                                if let Some(pos) = act.right_clicked {
                                    right_clicked = Some((entry.catalog_id, pos));
                                }
                            }
                        },
                    );
                }
            });
    });
    state.catalog.cached_fav_set = fav_set;
    if armed_click {
        state.dock.bottom_dock_open = false;
        state.modals.catalog_fav_menu = None;
    }
    right_clicked
}

pub(crate) fn draw_grid_tile(
    ui: &mut egui::Ui,
    data: &mut EditorUiContext<'_>,
    entry: &FurnitureEntry,
    tile_size: Vec2,
    flags: CatalogTileFlags,
    font_size_px: f32,
    lang: UiLanguage,
) -> CatalogTileAction {
    let (rect, resp) = ui.allocate_exact_size(tile_size, egui::Sense::click());
    let cr = CornerRadius::same(theme::radius::CARD);
    let bg = if flags.armed {
        if resp.hovered() {
            theme::GLASS_ACCENT_TINT_HOVER
        } else {
            theme::GLASS_ACCENT_TINT
        }
    } else if resp.hovered() {
        theme::GLASS_FILL_HOVER
    } else {
        rgba_glass(255, 255, 255, 5)
    };

    let painter = ui.painter();
    painter.rect_filled(rect, cr, bg);

    let icon_side = theme::thumb(Thumb::Tile);
    let icon_min = Pos2::new(rect.center().x - icon_side * 0.5, rect.top() + 4.0);
    let icon_rect = Rect::from_min_size(icon_min, Vec2::splat(icon_side));
    paint_icon_in_rect(painter, data, entry.icon_id, icon_rect);

    let micro_side = 10.0;
    if entry.dye_count > 0 {
        let palette_rect = Rect::from_min_size(
            Pos2::new(rect.right() - 4.0 - micro_side, rect.top() + 4.0),
            Vec2::splat(micro_side),
        );
        paint_icon(painter, palette_rect, IconKind::Palette, theme::GLASS_MUTED);
    }
    if !matches!(entry.special, SpecialBehavior::None) {
        let sparkle_rect = Rect::from_min_size(
            Pos2::new(rect.left() + 4.0, rect.top() + 4.0),
            Vec2::splat(micro_side),
        );
        paint_icon(painter, sparkle_rect, IconKind::Sparkle, theme::GLASS_MUTED);
    }
    if flags.favorite {
        let badge_center = Pos2::new(icon_rect.right() - 5.0, icon_rect.bottom() - 5.0);
        painter.circle_filled(badge_center, 6.5, theme::GLASS_INPUT_BG);
        paint_icon(
            painter,
            Rect::from_center_size(badge_center, Vec2::splat(micro_side)),
            IconKind::Star,
            theme::GLASS_AMBER,
        );
    }

    let text_rect = Rect::from_min_max(
        Pos2::new(rect.left() + 4.0, icon_rect.bottom() + 3.0),
        Pos2::new(rect.right() - 4.0, rect.bottom() - 4.0),
    );
    let small_sz = small_font_size(font_size_px);
    let mut job = egui::text::LayoutJob::single_section(
        entry.name.clone(),
        egui::TextFormat {
            font_id: egui::FontId::proportional(small_sz),
            color: theme::GLASS_TEXT,
            ..Default::default()
        },
    );
    job.wrap = egui::text::TextWrapping {
        max_width: text_rect.width().max(8.0),
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    let galley = painter.layout_job(job);
    let x = (text_rect.center().x - galley.size().x * 0.5).max(text_rect.left());
    let y = text_rect.center().y - galley.size().y * 0.5;
    painter
        .with_clip_rect(text_rect)
        .galley(Pos2::new(x, y), galley, theme::GLASS_TEXT);

    let resp = resp.on_hover_ui(|ui| {
        draw_catalog_entry_tooltip(ui, entry, lang);
    });
    let right_clicked = resp.secondary_clicked().then(|| {
        ui.input(|i| i.pointer.interact_pos())
            .unwrap_or_else(|| rect.center())
    });
    CatalogTileAction {
        clicked: resp.clicked(),
        right_clicked,
    }
}

pub(super) fn draw_catalog_fav_context_menu(
    ui: &mut egui::Ui,
    catalog: &HousingCatalog,
    scope: ZoneScope,
    just_opened: bool,
    state: &mut EditorUiState,
) {
    if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        state.modals.catalog_fav_menu = None;
        return;
    }
    let Some(menu) = state.modals.catalog_fav_menu else {
        return;
    };
    let lang = state.prefs.ui_lang;
    if menu.scope != scope {
        state.modals.catalog_fav_menu = None;
        return;
    }
    let is_fav = state
        .prefs
        .favorite_furniture
        .entries
        .contains(&FurnitureFavorite {
            scope,
            catalog_id: menu.catalog_id,
        });
    let item_name = catalog
        .furniture_by_catalog(scope, menu.catalog_id)
        .map_or_else(
            || {
                let id_str = menu.catalog_id.to_string();
                lang.tf("catalog.item_fallback", &[("id", &id_str)])
            },
            |e| e.name.clone(),
        );
    let menu_w = (clamp_font_size(state.prefs.font_size_px) * 13.0)
        .round()
        .clamp(176.0, 260.0);
    let mut toggled = false;

    let area_resp = egui::Area::new(egui::Id::new("mp_catalog_fav_menu"))
        .order(egui::Order::Tooltip)
        .fixed_pos(menu.pos)
        .show(ui.ctx(), |ui| {
            theme::overlay_frame().show(ui, |ui| {
                ui.set_min_width(menu_w);
                ui.set_max_width(menu_w + 56.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(&item_name).strong().color(theme::GLASS_TEXT));
                });
                ui.add_space(theme::sp::M);
                let (icon, label, color) = if is_fav {
                    (
                        IconKind::Close,
                        lang.t("catalog.fav_remove"),
                        theme::GLASS_MUTED,
                    )
                } else {
                    (
                        IconKind::Star,
                        lang.t("catalog.fav_add"),
                        theme::GLASS_AMBER,
                    )
                };
                if theme::icon_text_full_width_button(ui, false, icon, label, color, "").clicked() {
                    toggled = true;
                }
            });
        });

    if toggled {
        state.toggle_favorite_furniture(menu.scope, menu.catalog_id);
        state.modals.catalog_fav_menu = None;
        return;
    }

    if !just_opened && area_resp.response.clicked_elsewhere() {
        state.modals.catalog_fav_menu = None;
    }
}

fn paint_icon_in_rect(
    painter: &egui::Painter,
    data: &mut EditorUiContext<'_>,
    icon_id: u32,
    rect: Rect,
) {
    painter.rect_filled(
        rect,
        CornerRadius::same(theme::radius::CARD),
        theme::GLASS_PLACEHOLDER,
    );
    if icon_id != 0
        && let Some(uv) = data.icon_atlas.request_uv(icon_id, data.frame_index)
    {
        painter.image(data.icon_atlas_texture_id, rect, uv, Color32::WHITE);
    } else {
        painter.circle_filled(rect.center(), 4.0, theme::GLASS_MUTED.gamma_multiply(0.35));
    }
}

fn draw_catalog_entry_tooltip(ui: &mut egui::Ui, entry: &FurnitureEntry, lang: UiLanguage) {
    ui.label(RichText::new(&entry.name).strong().color(theme::GLASS_TEXT));
    let dye_str = if entry.dye_count > 0 {
        lang.t("catalog.tooltip_dyeable")
    } else {
        lang.t("catalog.tooltip_undyeable")
    };
    let category = i18n_placement_filter_label(lang, Some(entry.category));
    let meta = if entry.has_lighting_asset() {
        lang.tf(
            "catalog.tooltip_meta_light",
            &[("category", category), ("dye", dye_str)],
        )
    } else {
        lang.tf(
            "catalog.tooltip_meta",
            &[("category", category), ("dye", dye_str)],
        )
    };
    ui.label(RichText::new(meta).small().color(theme::GLASS_MUTED));
    ui.label(
        RichText::new(lang.t("catalog.tooltip_actions"))
            .small()
            .color(theme::GLASS_TEXT_DIM),
    );
}
