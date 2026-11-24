use egui::{Color32, CornerRadius, Pos2, Rect, RichText, Stroke, Vec2};

use crate::catalog::search::{CatalogQuery, SpecialFilter};
use crate::catalog::types::{FurnitureEntry, FurnitureSubTags, PlacementCategory, SpecialBehavior};
use crate::catalog::{CatalogLoadState, HousingCatalog};
use crate::scene::ids::ZoneScope;

use super::icons::{IconKind, frameless_icon_button, selectable_icon_button};
use super::{
    CatalogFilterKey, CatalogViewMode, EditorUiCommand, EditorUiContext, EditorUiState,
    GLASS_ACCENT, GLASS_AMBER, GLASS_BORDER, GLASS_CARD_BG, GLASS_CARD_SELECTED, GLASS_MUTED,
    GLASS_TEXT, clamp_font_size, small_font_size,
};

pub const CATALOG_LIST_SPACING_Y: f32 = 4.0;
pub const CATALOG_GRID_SPACING: f32 = 6.0;

pub fn catalog_list_row_height(font_size_px: f32) -> f32 {
    let px = clamp_font_size(font_size_px);
    (px * 2.5 + 9.0).round().max(38.0)
}

pub fn catalog_grid_tile_height(tile_w: f32, font_size_px: f32) -> f32 {
    let small_sz = small_font_size(font_size_px);
    let icon_side = (tile_w - 20.0).clamp(44.0, 66.0);
    (7.0 + icon_side + 5.0 + (small_sz * 2.65).ceil() + 5.0).round()
}

pub fn draw_catalog_drawer(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let Some(catalog) = data.catalog else {
        draw_catalog_loading_state(ui, data.catalog_state, commands);
        return;
    };

    draw_catalog_header(ui, state, catalog, commands);
    draw_search_bar(ui, state);
    draw_category_and_tag_filters(ui, state, data.session.active_scope());

    let scope = data.session.active_scope();
    refresh_catalog_cache(state, catalog, scope);

    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!("결과 {}개", state.catalog.cached_indices.len()))
                .small()
                .color(GLASS_MUTED),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if has_active_filters(&state.catalog) && ui.small_button("필터 초기화").clicked() {
                clear_catalog_filters(&mut state.catalog);
            }
        });
    });
    ui.separator();

    if state.catalog.cached_indices.is_empty() {
        ui.add_space(16.0);
        ui.centered_and_justified(|ui| {
            ui.colored_label(GLASS_MUTED, "조건에 맞는 가구가 없습니다.");
        });
        return;
    }

    let active_ghost_id = data.active_ghost.map(|g| g.catalog_id as u16);
    match state.catalog.view_mode {
        CatalogViewMode::Grid => {
            draw_catalog_grid(ui, state, data, catalog, active_ghost_id, commands);
        }
        CatalogViewMode::List => {
            draw_catalog_list(ui, state, data, catalog, active_ghost_id, commands);
        }
    }
}

fn draw_catalog_loading_state(
    ui: &mut egui::Ui,
    load_state: &CatalogLoadState,
    commands: &mut Vec<EditorUiCommand>,
) {
    ui.strong("가구 카탈로그");
    ui.separator();
    ui.add_space(16.0);
    match load_state {
        CatalogLoadState::Idle | CatalogLoadState::Loading { .. } => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("FFXIV 7.58 가구 카탈로그 불러오는 중...");
            });
            ui.small("백그라운드에서 EXD 시트를 읽고 있습니다.");
        }
        CatalogLoadState::Failed(err) => {
            ui.colored_label(GLASS_AMBER, "카탈로그 로드 실패");
            ui.small(err);
            ui.add_space(6.0);
            if ui.button("다시 시도").clicked() {
                commands.push(EditorUiCommand::RetryCatalogLoad);
            }
        }
        CatalogLoadState::Ready(_) => {
            ui.label("카탈로그 준비 중...");
        }
    }
}

fn draw_catalog_header(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    catalog: &HousingCatalog,
    commands: &mut Vec<EditorUiCommand>,
) {
    let toggle_side = (state.font_size_px + 8.0).round().clamp(20.0, 28.0);
    ui.horizontal(|ui| {
        ui.strong("카탈로그");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let is_list = state.catalog.view_mode == CatalogViewMode::List;
            if selectable_icon_button(
                ui,
                is_list,
                IconKind::ListView,
                Vec2::splat(toggle_side),
                GLASS_MUTED,
                "목록 보기",
            )
            .clicked()
            {
                state.catalog.view_mode = CatalogViewMode::List;
            }
            if selectable_icon_button(
                ui,
                !is_list,
                IconKind::GridView,
                Vec2::splat(toggle_side),
                GLASS_MUTED,
                "격자 보기",
            )
            .clicked()
            {
                state.catalog.view_mode = CatalogViewMode::Grid;
            }

            if !catalog.available_langs.is_empty() {
                let mut selected_lang = catalog.active_lang;
                let mut changed = false;
                egui::ComboBox::from_id_salt("mp_catalog_lang")
                    .width(96.0)
                    .selected_text(selected_lang.code().to_uppercase())
                    .show_ui(ui, |ui| {
                        for &lang in &catalog.available_langs {
                            if ui
                                .selectable_value(&mut selected_lang, lang, lang.display_label())
                                .changed()
                            {
                                changed = true;
                            }
                        }
                    });
                if changed && selected_lang != catalog.active_lang {
                    commands.push(EditorUiCommand::SetCatalogLanguage(selected_lang));
                }
            }
        });
    });
}

fn draw_search_bar(ui: &mut egui::Ui, state: &mut EditorUiState) {
    let clear_side = (state.font_size_px + 6.0).round().clamp(18.0, 26.0);
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let w = (ui.available_width()
            - if state.catalog.search.is_empty() {
                0.0
            } else {
                clear_side + 6.0
            })
        .max(100.0);
        let resp = ui.add(
            egui::TextEdit::singleline(&mut state.catalog.search)
                .desired_width(w)
                .hint_text("이름 · 초성(ㅍㅌㅅ) · ID 검색 (Ctrl+F)"),
        );
        if state.focus_catalog_search {
            resp.request_focus();
            state.focus_catalog_search = false;
        }
        if !state.catalog.search.is_empty()
            && frameless_icon_button(
                ui,
                IconKind::Close,
                Vec2::splat(clear_side),
                GLASS_MUTED,
                true,
                "검색어 지우기",
            )
            .clicked()
        {
            state.catalog.search.clear();
        }
    });
}

fn draw_category_and_tag_filters(ui: &mut egui::Ui, state: &mut EditorUiState, scope: ZoneScope) {
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(4.0, 3.0);
        if scope == ZoneScope::Interior {
            let cats: [(Option<PlacementCategory>, &str); 6] = [
                (None, "전체"),
                (Some(PlacementCategory::Floor), "바닥"),
                (Some(PlacementCategory::Table), "탁자"),
                (Some(PlacementCategory::Tabletop), "탁상"),
                (Some(PlacementCategory::WallMounted), "벽걸이"),
                (Some(PlacementCategory::Rug), "러그"),
            ];
            for (cat, lbl) in cats {
                if ui
                    .selectable_label(state.catalog.category == cat, lbl)
                    .clicked()
                {
                    state.catalog.category = cat;
                }
            }
        } else {
            let _ = ui.selectable_label(true, "정원구 (P2)");
        }
    });

    ui.add_space(2.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(4.0, 3.0);
        let tags: [(u16, &str); 6] = [
            (FurnitureSubTags::LOFT, "로프트"),
            (FurnitureSubTags::PARTITION, "칸막이"),
            (FurnitureSubTags::LIGHTING, "조명"),
            (FurnitureSubTags::FAUX_WINDOW, "창문"),
            (FurnitureSubTags::STAGE, "무대"),
            (FurnitureSubTags::SEATING, "좌석"),
        ];
        for (bit, lbl) in tags {
            let on = (state.catalog.sub_tags_mask & bit) != 0;
            if ui
                .selectable_label(on, RichText::new(lbl).small())
                .clicked()
            {
                state.catalog.sub_tags_mask ^= bit;
            }
        }
    });

    ui.add_space(2.0);
    ui.horizontal(|ui| {
        let special_label = special_filter_label(state.catalog.special);
        egui::ComboBox::from_id_salt("mp_catalog_special")
            .width(114.0)
            .selected_text(special_label)
            .show_ui(ui, |ui| {
                let choices = [
                    (None, "특수: 전체"),
                    (Some(SpecialFilter::AnySpecial), "모든 특수"),
                    (Some(SpecialFilter::InteractiveSwitch), "스위치/조명"),
                    (Some(SpecialFilter::Aquarium), "수족관"),
                    (Some(SpecialFilter::MaterialSlot), "재질 슬롯"),
                    (Some(SpecialFilter::Vase), "화병"),
                    (Some(SpecialFilter::PictureFrame), "액자"),
                    (Some(SpecialFilter::BlankPartition), "빈 칸막이"),
                    (Some(SpecialFilter::AnglersCanvas), "어탁 액자"),
                    (Some(SpecialFilter::Food), "음식"),
                    (Some(SpecialFilter::Orchestrion), "오케스트리온"),
                    (Some(SpecialFilter::NpcPermit), "NPC 고용 증서"),
                ];
                for (val, lbl) in choices {
                    ui.selectable_value(&mut state.catalog.special, val, lbl);
                }
            });

        if ui
            .selectable_label(state.catalog.dyeable_only, "염색 가능")
            .clicked()
        {
            state.catalog.dyeable_only = !state.catalog.dyeable_only;
        }
    });
}

fn special_filter_label(filter: Option<SpecialFilter>) -> &'static str {
    match filter {
        None => "특수: 전체",
        Some(SpecialFilter::AnySpecial) => "모든 특수",
        Some(SpecialFilter::InteractiveSwitch) => "스위치/조명",
        Some(SpecialFilter::Aquarium) => "수족관",
        Some(SpecialFilter::MaterialSlot) => "재질 슬롯",
        Some(SpecialFilter::Vase) => "화병",
        Some(SpecialFilter::PictureFrame) => "액자",
        Some(SpecialFilter::BlankPartition) => "빈 칸막이",
        Some(SpecialFilter::AnglersCanvas) => "어탁 액자",
        Some(SpecialFilter::Food) => "음식",
        Some(SpecialFilter::NpcPermit) => "NPC",
        Some(SpecialFilter::Orchestrion) => "오케스트리온",
    }
}

fn has_active_filters(cat: &super::CatalogDrawerState) -> bool {
    !cat.search.is_empty()
        || cat.category.is_some()
        || cat.sub_tags_mask != 0
        || cat.special.is_some()
        || cat.dyeable_only
}

fn clear_catalog_filters(cat: &mut super::CatalogDrawerState) {
    cat.search.clear();
    cat.category = None;
    cat.sub_tags_mask = 0;
    cat.special = None;
    cat.dyeable_only = false;
}

fn refresh_catalog_cache(state: &mut EditorUiState, catalog: &HousingCatalog, scope: ZoneScope) {
    let key = CatalogFilterKey {
        lang: catalog.active_lang,
        catalog_len: catalog.furniture.len(),
        scope,
        text: state.catalog.search.clone(),
        category: state.catalog.category,
        sub_tags_mask: state.catalog.sub_tags_mask,
        special: state.catalog.special,
        dyeable_only: state.catalog.dyeable_only,
    };
    if state.catalog.cached_key.as_ref() == Some(&key) {
        return;
    }
    let query = CatalogQuery {
        text: state.catalog.search.clone(),
        domain: Some(scope),
        category: state.catalog.category,
        sub_tags_mask: state.catalog.sub_tags_mask,
        special: state.catalog.special,
        dyeable_only: state.catalog.dyeable_only,
        hide_npc_permits: false,
    };
    state.catalog.cached_indices = catalog.search(&query);
    state.catalog.cached_key = Some(key);
}

fn draw_catalog_grid(
    ui: &mut egui::Ui,
    state: &EditorUiState,
    data: &mut EditorUiContext<'_>,
    catalog: &HousingCatalog,
    active_ghost_id: Option<u16>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let spacing = CATALOG_GRID_SPACING;
    let font_size = clamp_font_size(state.font_size_px);
    let min_tile_w = (80.0 + font_size * 0.6).round();
    let avail_w = ui.available_width().max(min_tile_w * 2.0);
    let cols = ((avail_w + spacing) / (min_tile_w + spacing))
        .floor()
        .max(2.0) as usize;
    let tile_w = ((avail_w - spacing * (cols as f32 - 1.0)) / cols as f32).max(68.0);
    let tile_h = catalog_grid_tile_height(tile_w, font_size);
    let tile_size = Vec2::new(tile_w, tile_h);
    let total = state.catalog.cached_indices.len();
    let row_count = total.div_ceil(cols);

    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = spacing;
        egui::ScrollArea::vertical()
            .id_salt("mp_catalog_grid_scroll")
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
                                let entry = &catalog.furniture[entry_idx];
                                let armed = active_ghost_id == Some(entry.catalog_id);
                                if draw_grid_tile(ui, data, entry, tile_size, armed, font_size) {
                                    commands.push(EditorUiCommand::ArmPlacementGhost {
                                        catalog_id: entry.catalog_id,
                                        item_id: entry.item_id,
                                    });
                                }
                            }
                        },
                    );
                }
            });
    });
}

pub(crate) fn draw_grid_tile(
    ui: &mut egui::Ui,
    data: &mut EditorUiContext<'_>,
    entry: &FurnitureEntry,
    tile_size: Vec2,
    armed: bool,
    font_size_px: f32,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(tile_size, egui::Sense::click());
    let bg = if armed {
        GLASS_CARD_SELECTED
    } else if resp.hovered() {
        Color32::from_rgba_premultiplied(34, 42, 58, 224)
    } else {
        GLASS_CARD_BG
    };
    let border = if armed || resp.hovered() {
        GLASS_ACCENT
    } else {
        GLASS_BORDER
    };

    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(6), bg);
    painter.rect_stroke(
        rect,
        CornerRadius::same(6),
        Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );

    let icon_side = (tile_size.x - 20.0).clamp(44.0, 66.0);
    let icon_min = Pos2::new(rect.center().x - icon_side * 0.5, rect.top() + 7.0);
    let icon_rect = Rect::from_min_size(icon_min, Vec2::splat(icon_side));
    paint_icon_in_rect(painter, data, entry.icon_id, icon_rect);

    if entry.dye_count > 0 {
        painter.circle_filled(
            Pos2::new(rect.right() - 8.0, rect.top() + 8.0),
            3.2,
            GLASS_ACCENT,
        );
    }
    if !matches!(entry.special, SpecialBehavior::None) {
        painter.circle_filled(
            Pos2::new(rect.left() + 8.0, rect.top() + 8.0),
            3.2,
            GLASS_AMBER,
        );
    }

    let text_rect = Rect::from_min_max(
        Pos2::new(rect.left() + 4.0, icon_rect.bottom() + 4.0),
        Pos2::new(rect.right() - 4.0, rect.bottom() - 4.0),
    );
    let galley = painter.layout(
        entry.name.clone(),
        egui::FontId::proportional(small_font_size(font_size_px)),
        GLASS_TEXT,
        text_rect.width(),
    );
    painter
        .with_clip_rect(text_rect)
        .galley(text_rect.left_top(), galley, GLASS_TEXT);

    resp.on_hover_text(catalog_entry_tooltip(entry)).clicked()
}

fn draw_catalog_list(
    ui: &mut egui::Ui,
    state: &EditorUiState,
    data: &mut EditorUiContext<'_>,
    catalog: &HousingCatalog,
    active_ghost_id: Option<u16>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let font_size = clamp_font_size(state.font_size_px);
    let row_h = catalog_list_row_height(font_size);
    let total = state.catalog.cached_indices.len();
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = CATALOG_LIST_SPACING_Y;
        egui::ScrollArea::vertical()
            .id_salt("mp_catalog_list_scroll")
            .auto_shrink([false, false])
            .show_rows(ui, row_h, total, |ui, row_range| {
                for row in row_range {
                    let entry = &catalog.furniture[state.catalog.cached_indices[row]];
                    let armed = active_ghost_id == Some(entry.catalog_id);
                    if draw_list_row(ui, data, entry, armed, row_h, font_size) {
                        commands.push(EditorUiCommand::ArmPlacementGhost {
                            catalog_id: entry.catalog_id,
                            item_id: entry.item_id,
                        });
                    }
                }
            });
    });
}

pub(crate) fn draw_list_row(
    ui: &mut egui::Ui,
    data: &mut EditorUiContext<'_>,
    entry: &FurnitureEntry,
    armed: bool,
    row_h: f32,
    font_size_px: f32,
) -> bool {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, row_h), egui::Sense::click());
    let bg = if armed {
        GLASS_CARD_SELECTED
    } else if resp.hovered() {
        Color32::from_rgba_premultiplied(34, 42, 58, 224)
    } else {
        GLASS_CARD_BG
    };
    ui.painter().rect_filled(rect, CornerRadius::same(5), bg);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(5),
        Stroke::new(1.0, if armed { GLASS_ACCENT } else { GLASS_BORDER }),
        egui::StrokeKind::Inside,
    );

    let icon_side = (row_h - 8.0).clamp(26.0, 52.0);
    let icon_rect = Rect::from_center_size(
        Pos2::new(rect.left() + 5.0 + icon_side * 0.5, rect.center().y),
        Vec2::splat(icon_side),
    );
    paint_icon_in_rect(ui.painter(), data, entry.icon_id, icon_rect);

    let text_left = icon_rect.right() + 8.0;
    let text_clip = Rect::from_min_max(
        Pos2::new(text_left, rect.top() + 2.0),
        Pos2::new((rect.right() - 8.0).max(text_left), rect.bottom() - 2.0),
    );
    let clipped = ui.painter().with_clip_rect(text_clip);
    clipped.text(
        Pos2::new(text_left, rect.top() + row_h * 0.34),
        egui::Align2::LEFT_CENTER,
        &entry.name,
        egui::FontId::proportional(font_size_px),
        GLASS_TEXT,
    );
    let sub = if entry.alias_name.is_empty() {
        format!("#{} · {}", entry.catalog_id, category_label(entry.category))
    } else {
        format!("{} · #{}", entry.alias_name, entry.catalog_id)
    };
    clipped.text(
        Pos2::new(text_left, rect.top() + row_h * 0.72),
        egui::Align2::LEFT_CENTER,
        sub,
        egui::FontId::proportional(small_font_size(font_size_px)),
        GLASS_MUTED,
    );

    resp.on_hover_text(catalog_entry_tooltip(entry)).clicked()
}

fn paint_icon_in_rect(
    painter: &egui::Painter,
    data: &mut EditorUiContext<'_>,
    icon_id: u32,
    rect: Rect,
) {
    painter.rect_filled(rect, CornerRadius::same(4), super::GLASS_PLACEHOLDER);
    if icon_id != 0
        && let Some(uv) = data.icon_atlas.request_uv(icon_id, data.frame_index)
    {
        painter.image(data.icon_atlas_texture_id, rect, uv, Color32::WHITE);
    } else {
        painter.circle_filled(
            rect.center(),
            4.0,
            Color32::from_rgba_premultiplied(120, 134, 158, 90),
        );
    }
    painter.rect_stroke(
        rect,
        CornerRadius::same(4),
        Stroke::new(1.0, GLASS_BORDER),
        egui::StrokeKind::Inside,
    );
}

fn category_label(cat: PlacementCategory) -> &'static str {
    match cat {
        PlacementCategory::Floor => "바닥",
        PlacementCategory::Table => "탁자",
        PlacementCategory::Tabletop => "탁상",
        PlacementCategory::WallMounted => "벽걸이",
        PlacementCategory::Rug => "러그",
        PlacementCategory::OutdoorFurnishing => "정원구",
    }
}

fn catalog_entry_tooltip(entry: &FurnitureEntry) -> String {
    let mut lines = vec![entry.name.clone()];
    if !entry.alias_name.is_empty() {
        lines.push(entry.alias_name.clone());
    }
    let dye_str = if entry.dye_count > 0 {
        "염색 가능"
    } else {
        "염색 불가"
    };
    lines.push(format!(
        "{} · {} · Catalog #{} / Item #{}",
        category_label(entry.category),
        dye_str,
        entry.catalog_id,
        entry.item_id
    ));
    lines.push("클릭하여 배치 고스트 시작".to_owned());
    lines.join("\n")
}
