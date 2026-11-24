use egui::{Color32, CornerRadius, Frame, Margin, Pos2, Rect, RichText, Stroke, Vec2};

use crate::assets::exd_fast::ExhLang;
use crate::catalog::search::{CatalogQuery, CatalogSort, SpecialFilter};
use crate::catalog::types::{CatalogRole, FurnitureEntry, PlacementCategory, SpecialBehavior};
use crate::catalog::{CatalogLoadState, HousingCatalog};
use crate::scene::ids::ZoneScope;

use super::icons::{
    IconKind, frameless_icon_button, icon_text_full_width_button, paint_icon,
    selectable_icon_button,
};
use super::{
    CatalogFavMenuState, CatalogFilterKey, CatalogViewMode, EditorUiCommand, EditorUiContext,
    EditorUiState, GLASS_ACCENT, GLASS_AMBER, GLASS_BORDER, GLASS_CARD_BG, GLASS_CARD_SELECTED,
    GLASS_MUTED, GLASS_TEXT, clamp_font_size, small_font_size,
};

pub const CATALOG_LIST_SPACING_Y: f32 = 4.0;
pub const CATALOG_GRID_SPACING: f32 = 6.0;
const WIDE_CATALOG_THRESHOLD: f32 = 680.0;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct CatalogTileFlags {
    pub armed: bool,
    pub favorite: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct CatalogTileAction {
    pub clicked: bool,
    pub right_clicked: Option<Pos2>,
}

pub fn catalog_role_label(role: CatalogRole) -> &'static str {
    match role {
        CatalogRole::Structure => "건축·구조",
        CatalogRole::WindowsDrapes => "창문·채광",
        CatalogRole::Lighting => "조명·광원",
        CatalogRole::SeatingBeds => "좌석·침구",
        CatalogRole::TablesStorage => "테이블·수납",
        CatalogRole::NatureGreenery => "식물·자연",
        CatalogRole::WallFabric => "벽장식·패브릭",
        CatalogRole::FoodProps => "음식·소품",
        CatalogRole::FunctionalNpc => "기능·NPC",
    }
}

pub fn catalog_sort_label(sort: CatalogSort) -> &'static str {
    match sort {
        CatalogSort::PatchNewest => "최신 패치순",
        CatalogSort::GameDefault => "게임순",
        CatalogSort::PatchOldest => "오래된순",
    }
}

pub fn catalog_list_row_height(font_size_px: f32) -> f32 {
    let px = clamp_font_size(font_size_px);
    (px * 2.5 + 9.0).round().max(38.0)
}

pub fn catalog_grid_tile_height(tile_w: f32, font_size_px: f32) -> f32 {
    let small_sz = small_font_size(font_size_px);
    let icon_side = (tile_w - 20.0).clamp(44.0, 66.0);
    (7.0 + icon_side + 5.0 + (small_sz * 2.65).ceil() + 5.0).round()
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct CatalogLangChoices<'a> {
    pub active_lang: ExhLang,
    pub available_langs: &'a [ExhLang],
}

pub fn draw_catalog_drawer(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let Some(catalog) = data.catalog else {
        state.catalog_fav_menu = None;
        draw_catalog_loading_state(ui, data.catalog_state, commands);
        return;
    };

    let scope = data.session.active_scope();
    let lang_choices = CatalogLangChoices {
        active_lang: catalog.active_lang,
        available_langs: &catalog.available_langs,
    };
    let wide = ui.available_width() >= WIDE_CATALOG_THRESHOLD;
    let _ = draw_catalog_toolbar_measured(ui, state, scope, lang_choices, commands);
    refresh_catalog_cache(state, catalog, scope);
    if wide {
        ui.add_space(3.0);
        draw_wide_catalog_bar2(ui, state, scope);
    } else {
        draw_narrow_result_bar(ui, state);
    }
    ui.separator();

    let mut just_opened_fav_menu = false;
    if state.catalog.cached_indices.is_empty() {
        ui.add_space(16.0);
        ui.centered_and_justified(|ui| {
            let empty_msg = if state.catalog.favorites_only {
                "즐겨찾기한 가구가 없습니다.\n가구 항목을 우클릭해 즐겨찾기에 추가하세요."
            } else {
                "조건에 맞는 가구가 없습니다."
            };
            ui.colored_label(GLASS_MUTED, empty_msg);
        });
    } else {
        let active_ghost_id = data.active_ghost.map(|g| g.catalog_id as u16);
        let right_clicked = match state.catalog.view_mode {
            CatalogViewMode::Grid => {
                draw_catalog_grid(ui, state, data, catalog, active_ghost_id, commands)
            }
            CatalogViewMode::List => {
                draw_catalog_list(ui, state, data, catalog, active_ghost_id, commands)
            }
        };
        if let Some((catalog_id, pos)) = right_clicked {
            state.catalog_fav_menu = Some(CatalogFavMenuState { catalog_id, pos });
            just_opened_fav_menu = true;
        }
    }

    if state.catalog_fav_menu.is_some() {
        draw_catalog_fav_context_menu(
            ui,
            catalog,
            scope,
            data.repo.root(),
            just_opened_fav_menu,
            state,
        );
    }
}

pub(crate) fn draw_catalog_toolbar_measured(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    scope: ZoneScope,
    lang_choices: CatalogLangChoices<'_>,
    commands: &mut Vec<EditorUiCommand>,
) -> Vec<Rect> {
    if ui.available_width() >= WIDE_CATALOG_THRESHOLD {
        draw_wide_catalog_bar1(ui, state, scope, lang_choices, commands)
    } else {
        draw_catalog_header(ui, state, lang_choices, commands);
        draw_search_bar(ui, state);
        draw_narrow_role_and_secondary_filters(ui, state, scope)
    }
}

fn catalog_toolbar_row_height(ui: &egui::Ui, font_size_px: f32) -> f32 {
    let px = clamp_font_size(font_size_px);
    let body_h = ui.text_style_height(&egui::TextStyle::Body);
    let small_h = small_font_size(px);
    let pad_y = ui.spacing().button_padding.y * 2.0;
    let content_h = body_h.max(small_h).max(ui.spacing().icon_width) + pad_y;
    content_h
        .max(ui.spacing().interact_size.y)
        .max((px + 8.0).round().clamp(22.0, 28.0))
        .ceil()
}

fn draw_wide_catalog_bar1(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    scope: ZoneScope,
    lang_choices: CatalogLangChoices<'_>,
    commands: &mut Vec<EditorUiCommand>,
) -> Vec<Rect> {
    let avail_w = ui.available_width();
    let gap = 4.0;
    let row_h = catalog_toolbar_row_height(ui, state.font_size_px);
    let lang_w = if lang_choices.available_langs.is_empty() {
        0.0
    } else {
        (state.font_size_px * 3.2 + 18.0).round().clamp(58.0, 74.0)
    };
    let right_reserve =
        row_h * 3.0 + gap * 3.0 + if lang_w > 0.0 { lang_w + gap } else { 0.0 } + 8.0;
    let left_budget = (avail_w - right_reserve).max(200.0);
    let combo_count = if scope == ZoneScope::Interior {
        3.0
    } else {
        2.0
    };
    let combo_w = (left_budget * 0.18).floor().clamp(94.0, 118.0);
    let combos_total = combo_w * combo_count + gap * combo_count;
    let clear_reserve = if state.catalog.search.is_empty() {
        0.0
    } else {
        row_h + gap
    };
    let search_w = (left_budget - combos_total - clear_reserve - gap).clamp(140.0, 260.0);

    let mut combo_rects = Vec::with_capacity(3);
    ui.allocate_ui_with_layout(
        Vec2::new(avail_w, row_h),
        egui::Layout::left_to_right(egui::Align::Min),
        |ui| {
            ui.spacing_mut().interact_size.y = row_h;
            ui.spacing_mut().item_spacing.x = gap;

            let resp = ui.add(
                egui::TextEdit::singleline(&mut state.catalog.search)
                    .desired_width(search_w)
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
                    Vec2::splat(row_h),
                    GLASS_MUTED,
                    true,
                    "검색어 지우기",
                )
                .clicked()
            {
                state.catalog.search.clear();
            }

            combo_rects = draw_catalog_filter_combos(ui, state, scope, combo_w);

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                ui.spacing_mut().interact_size.y = row_h;
                ui.spacing_mut().item_spacing.x = gap;
                draw_catalog_view_and_lang_controls(
                    ui,
                    state,
                    lang_choices,
                    row_h,
                    lang_w,
                    commands,
                );
            });
        },
    );
    combo_rects
}

fn draw_wide_catalog_bar2(ui: &mut egui::Ui, state: &mut EditorUiState, scope: ZoneScope) {
    let avail_w = ui.available_width();
    let has_filters = has_active_filters(&state.catalog);
    let font_scale = clamp_font_size(state.font_size_px) / super::DEFAULT_FONT_SIZE_PX;
    let stats_w = (if has_filters { 156.0 } else { 78.0 } * font_scale).ceil();
    let chips_w = (avail_w - stats_w - 8.0).max(200.0);

    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.allocate_ui_with_layout(
            Vec2::new(chips_w, 0.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_max_width(chips_w);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(4.0, 3.0);
                    draw_role_filter_chips(ui, state, scope);
                    ui.separator();
                    draw_attribute_filter_chips(ui, state);
                });
            },
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if has_filters && ui.small_button("필터 초기화").clicked() {
                clear_catalog_filters(&mut state.catalog);
            }
            ui.label(
                RichText::new(format!("결과 {}개", state.catalog.cached_indices.len()))
                    .small()
                    .color(GLASS_MUTED),
            );
        });
    });
}

fn draw_narrow_result_bar(ui: &mut egui::Ui, state: &mut EditorUiState) {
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
            ui.small("게임 클라이언트에서 가구 목록을 불러오고 있습니다.");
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
    lang_choices: CatalogLangChoices<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let row_h = catalog_toolbar_row_height(ui, state.font_size_px);
    let lang_w = 66.0;
    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), row_h),
        egui::Layout::left_to_right(egui::Align::Min),
        |ui| {
            ui.spacing_mut().interact_size.y = row_h;
            ui.strong("카탈로그");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                ui.spacing_mut().interact_size.y = row_h;
                ui.spacing_mut().item_spacing.x = 4.0;
                draw_catalog_view_and_lang_controls(
                    ui,
                    state,
                    lang_choices,
                    row_h,
                    lang_w,
                    commands,
                );
            });
        },
    );
}

fn draw_catalog_view_and_lang_controls(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    lang_choices: CatalogLangChoices<'_>,
    toggle_side: f32,
    lang_w: f32,
    commands: &mut Vec<EditorUiCommand>,
) {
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
    let fav_on = state.catalog.favorites_only;
    let fav_col = if fav_on { GLASS_AMBER } else { GLASS_MUTED };
    if selectable_icon_button(
        ui,
        fav_on,
        IconKind::Star,
        Vec2::splat(toggle_side),
        fav_col,
        "즐겨찾기한 가구만 보기 (가구 우클릭으로 추가/제거)",
    )
    .clicked()
    {
        state.catalog.favorites_only = !state.catalog.favorites_only;
    }

    if !lang_choices.available_langs.is_empty() {
        let mut selected_lang = lang_choices.active_lang;
        let mut changed = false;
        egui::ComboBox::from_id_salt("mp_catalog_lang")
            .width(lang_w)
            .selected_text(RichText::new(selected_lang.code().to_uppercase()).small())
            .show_ui(ui, |ui| {
                for &lang in lang_choices.available_langs {
                    if ui
                        .selectable_value(&mut selected_lang, lang, lang.display_label())
                        .changed()
                    {
                        changed = true;
                    }
                }
            });
        if changed && selected_lang != lang_choices.active_lang {
            commands.push(EditorUiCommand::SetCatalogLanguage(selected_lang));
        }
    }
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
        .max(80.0);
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

fn draw_narrow_role_and_secondary_filters(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    scope: ZoneScope,
) -> Vec<Rect> {
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(4.0, 3.0);
        draw_role_filter_chips(ui, state, scope);
    });

    ui.add_space(3.0);
    let combo_rects = draw_narrow_filter_combos_row(ui, state, scope);

    ui.add_space(2.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(4.0, 3.0);
        draw_attribute_filter_chips(ui, state);
    });
    combo_rects
}

fn draw_role_filter_chips(ui: &mut egui::Ui, state: &mut EditorUiState, scope: ZoneScope) {
    if scope == ZoneScope::Interior {
        if ui
            .selectable_label(state.catalog.role.is_none(), RichText::new("전체").small())
            .clicked()
        {
            state.catalog.role = None;
        }
        for role in CatalogRole::ALL {
            let active = state.catalog.role == Some(role);
            if ui
                .selectable_label(active, RichText::new(catalog_role_label(role)).small())
                .clicked()
            {
                state.catalog.role = if active { None } else { Some(role) };
            }
        }
    } else {
        let _ = ui.selectable_label(true, "정원구 (준비 중)");
    }
}

fn draw_attribute_filter_chips(ui: &mut egui::Ui, state: &mut EditorUiState) {
    if ui
        .selectable_label(state.catalog.has_light_only, RichText::new("광원").small())
        .on_hover_text("빛을 내거나 빛줄기가 들어오는 가구만 보기")
        .clicked()
    {
        state.catalog.has_light_only = !state.catalog.has_light_only;
    }
    if ui
        .selectable_label(
            state.catalog.interactive_only,
            RichText::new("상호작용").small(),
        )
        .on_hover_text("스위치 · 수족관 · 재질 슬롯 등 상호작용 가구만 보기")
        .clicked()
    {
        state.catalog.interactive_only = !state.catalog.interactive_only;
    }
    if ui
        .selectable_label(state.catalog.dyeable_only, RichText::new("염색").small())
        .on_hover_text("염색 가능 가구만 보기")
        .clicked()
    {
        state.catalog.dyeable_only = !state.catalog.dyeable_only;
    }
}

fn draw_narrow_filter_combos_row(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    scope: ZoneScope,
) -> Vec<Rect> {
    let avail_w = ui.available_width();
    let gap = 4.0;
    let col_w = if scope == ZoneScope::Interior {
        ((avail_w - gap * 2.0) / 3.0).floor().max(68.0)
    } else {
        ((avail_w - gap) / 2.0).floor().max(68.0)
    };
    let row_h = catalog_toolbar_row_height(ui, state.font_size_px);

    let mut rects = Vec::with_capacity(3);
    ui.allocate_ui_with_layout(
        Vec2::new(avail_w, row_h),
        egui::Layout::left_to_right(egui::Align::Min),
        |ui| {
            ui.spacing_mut().interact_size.y = row_h;
            ui.spacing_mut().item_spacing.x = gap;
            rects = draw_catalog_filter_combos(ui, state, scope, col_w);
        },
    );
    rects
}

fn draw_catalog_filter_combos(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    scope: ZoneScope,
    col_w: f32,
) -> Vec<Rect> {
    let mut rects = Vec::with_capacity(3);
    let sort_resp = egui::ComboBox::from_id_salt("mp_catalog_sort")
        .width(col_w)
        .truncate()
        .selected_text(RichText::new(catalog_sort_label(state.catalog.sort)).small())
        .show_ui(ui, |ui| {
            for sort in [
                CatalogSort::PatchNewest,
                CatalogSort::GameDefault,
                CatalogSort::PatchOldest,
            ] {
                ui.selectable_value(&mut state.catalog.sort, sort, catalog_sort_label(sort));
            }
        })
        .response
        .on_hover_text("카탈로그 정렬 순서");
    rects.push(sort_resp.rect);

    if scope == ZoneScope::Interior {
        let place_resp = egui::ComboBox::from_id_salt("mp_catalog_placement")
            .width(col_w)
            .truncate()
            .selected_text(RichText::new(placement_filter_label(state.catalog.category)).small())
            .show_ui(ui, |ui| {
                let choices = [
                    (None, "배치: 전체"),
                    (Some(PlacementCategory::Floor), "바닥"),
                    (Some(PlacementCategory::Table), "탁자"),
                    (Some(PlacementCategory::Tabletop), "탁상"),
                    (Some(PlacementCategory::WallMounted), "벽걸이"),
                    (Some(PlacementCategory::Rug), "러그"),
                ];
                for (val, lbl) in choices {
                    ui.selectable_value(&mut state.catalog.category, val, lbl);
                }
            })
            .response
            .on_hover_text("배치 위치 필터");
        rects.push(place_resp.rect);
    }

    let special_resp = egui::ComboBox::from_id_salt("mp_catalog_special")
        .width(col_w)
        .truncate()
        .selected_text(RichText::new(special_filter_label(state.catalog.special)).small())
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
        })
        .response
        .on_hover_text("특수 기능 필터");
    rects.push(special_resp.rect);
    rects
}

fn placement_filter_label(cat: Option<PlacementCategory>) -> &'static str {
    match cat {
        None => "배치: 전체",
        Some(PlacementCategory::Floor) => "바닥",
        Some(PlacementCategory::Table) => "탁자",
        Some(PlacementCategory::Tabletop) => "탁상",
        Some(PlacementCategory::WallMounted) => "벽걸이",
        Some(PlacementCategory::Rug) => "러그",
        Some(PlacementCategory::OutdoorFurnishing) => "정원구",
    }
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
        || cat.role.is_some()
        || cat.category.is_some()
        || cat.special.is_some()
        || cat.has_light_only
        || cat.interactive_only
        || cat.dyeable_only
        || cat.favorites_only
}

fn clear_catalog_filters(cat: &mut super::CatalogDrawerState) {
    cat.search.clear();
    cat.role = None;
    cat.category = None;
    cat.special = None;
    cat.has_light_only = false;
    cat.interactive_only = false;
    cat.dyeable_only = false;
    cat.favorites_only = false;
}

pub(crate) fn refresh_catalog_cache(
    state: &mut EditorUiState,
    catalog: &HousingCatalog,
    scope: ZoneScope,
) {
    let fav_snapshot = if state.catalog.favorites_only {
        state.favorite_furniture.clone()
    } else {
        Vec::new()
    };
    let key = CatalogFilterKey {
        lang: catalog.active_lang,
        catalog_len: catalog.furniture.len(),
        scope,
        text: state.catalog.search.clone(),
        role: state.catalog.role,
        category: state.catalog.category,
        special: state.catalog.special,
        sort: state.catalog.sort,
        has_light_only: state.catalog.has_light_only,
        interactive_only: state.catalog.interactive_only,
        dyeable_only: state.catalog.dyeable_only,
        favorites_only: state.catalog.favorites_only,
        favorite_filter_ids: fav_snapshot,
    };
    if state.catalog.cached_key.as_ref() == Some(&key) {
        return;
    }
    let query = CatalogQuery {
        text: state.catalog.search.clone(),
        domain: Some(scope),
        category: state.catalog.category,
        role: state.catalog.role,
        sub_tags_mask: 0,
        special: state.catalog.special,
        dyeable_only: state.catalog.dyeable_only,
        has_light_only: state.catalog.has_light_only,
        interactive_only: state.catalog.interactive_only,
        hide_npc_permits: false,
        sort: state.catalog.sort,
    };
    let mut indices = catalog.search(&query);
    if state.catalog.favorites_only {
        indices.retain(|&idx| {
            state
                .favorite_furniture
                .contains(&catalog.furniture[idx].catalog_id)
        });
    }
    state.catalog.cached_indices = indices;
    state.catalog.cached_key = Some(key);
}

fn draw_catalog_grid(
    ui: &mut egui::Ui,
    state: &EditorUiState,
    data: &mut EditorUiContext<'_>,
    catalog: &HousingCatalog,
    active_ghost_id: Option<u16>,
    commands: &mut Vec<EditorUiCommand>,
) -> Option<(u16, Pos2)> {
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
    let mut right_clicked = None;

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
                                let flags = CatalogTileFlags {
                                    armed: active_ghost_id == Some(entry.catalog_id),
                                    favorite: state.favorite_furniture.contains(&entry.catalog_id),
                                };
                                let act =
                                    draw_grid_tile(ui, data, entry, tile_size, flags, font_size);
                                if act.clicked {
                                    commands.push(EditorUiCommand::ArmPlacementGhost {
                                        catalog_id: entry.catalog_id,
                                        item_id: entry.item_id,
                                    });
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
    right_clicked
}

pub(crate) fn draw_grid_tile(
    ui: &mut egui::Ui,
    data: &mut EditorUiContext<'_>,
    entry: &FurnitureEntry,
    tile_size: Vec2,
    flags: CatalogTileFlags,
    font_size_px: f32,
) -> CatalogTileAction {
    let (rect, resp) = ui.allocate_exact_size(tile_size, egui::Sense::click());
    let bg = if flags.armed {
        GLASS_CARD_SELECTED
    } else if resp.hovered() {
        Color32::from_rgba_premultiplied(34, 42, 58, 224)
    } else {
        GLASS_CARD_BG
    };
    let border = if flags.armed || resp.hovered() {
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
    if flags.favorite {
        let badge_center = Pos2::new(icon_rect.right() - 6.0, icon_rect.bottom() - 6.0);
        painter.circle_filled(
            badge_center,
            7.2,
            Color32::from_rgba_premultiplied(12, 14, 21, 225),
        );
        paint_icon(
            painter,
            Rect::from_center_size(badge_center, Vec2::splat(11.0)),
            IconKind::Star,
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

    let resp = resp.on_hover_text(catalog_entry_tooltip(entry));
    let right_clicked = resp.secondary_clicked().then(|| {
        ui.input(|i| i.pointer.interact_pos())
            .unwrap_or_else(|| rect.center())
    });
    CatalogTileAction {
        clicked: resp.clicked(),
        right_clicked,
    }
}

fn draw_catalog_list(
    ui: &mut egui::Ui,
    state: &EditorUiState,
    data: &mut EditorUiContext<'_>,
    catalog: &HousingCatalog,
    active_ghost_id: Option<u16>,
    commands: &mut Vec<EditorUiCommand>,
) -> Option<(u16, Pos2)> {
    let font_size = clamp_font_size(state.font_size_px);
    let row_h = catalog_list_row_height(font_size);
    let total = state.catalog.cached_indices.len();
    let mut right_clicked = None;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = CATALOG_LIST_SPACING_Y;
        egui::ScrollArea::vertical()
            .id_salt("mp_catalog_list_scroll")
            .auto_shrink([false, false])
            .show_rows(ui, row_h, total, |ui, row_range| {
                for row in row_range {
                    let entry = &catalog.furniture[state.catalog.cached_indices[row]];
                    let flags = CatalogTileFlags {
                        armed: active_ghost_id == Some(entry.catalog_id),
                        favorite: state.favorite_furniture.contains(&entry.catalog_id),
                    };
                    let act = draw_list_row(ui, data, entry, flags, row_h, font_size);
                    if act.clicked {
                        commands.push(EditorUiCommand::ArmPlacementGhost {
                            catalog_id: entry.catalog_id,
                            item_id: entry.item_id,
                        });
                    }
                    if let Some(pos) = act.right_clicked {
                        right_clicked = Some((entry.catalog_id, pos));
                    }
                }
            });
    });
    right_clicked
}

pub(crate) fn draw_list_row(
    ui: &mut egui::Ui,
    data: &mut EditorUiContext<'_>,
    entry: &FurnitureEntry,
    flags: CatalogTileFlags,
    row_h: f32,
    font_size_px: f32,
) -> CatalogTileAction {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, row_h), egui::Sense::click());
    let bg = if flags.armed {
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
        Stroke::new(
            1.0,
            if flags.armed {
                GLASS_ACCENT
            } else {
                GLASS_BORDER
            },
        ),
        egui::StrokeKind::Inside,
    );

    let icon_side = (row_h - 8.0).clamp(26.0, 52.0);
    let icon_rect = Rect::from_center_size(
        Pos2::new(rect.left() + 5.0 + icon_side * 0.5, rect.center().y),
        Vec2::splat(icon_side),
    );
    paint_icon_in_rect(ui.painter(), data, entry.icon_id, icon_rect);

    let right_pad = if flags.favorite { 24.0 } else { 8.0 };
    if flags.favorite {
        let star_center = Pos2::new(rect.right() - 12.0, rect.center().y);
        paint_icon(
            ui.painter(),
            Rect::from_center_size(star_center, Vec2::splat(13.0)),
            IconKind::Star,
            GLASS_AMBER,
        );
    }

    let text_left = icon_rect.right() + 8.0;
    let text_clip = Rect::from_min_max(
        Pos2::new(text_left, rect.top() + 2.0),
        Pos2::new(
            (rect.right() - right_pad).max(text_left),
            rect.bottom() - 2.0,
        ),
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

    let resp = resp.on_hover_text(catalog_entry_tooltip(entry));
    let right_clicked = resp.secondary_clicked().then(|| {
        ui.input(|i| i.pointer.interact_pos())
            .unwrap_or_else(|| rect.center())
    });
    CatalogTileAction {
        clicked: resp.clicked(),
        right_clicked,
    }
}

fn draw_catalog_fav_context_menu(
    ui: &mut egui::Ui,
    catalog: &HousingCatalog,
    scope: ZoneScope,
    presets_root: &std::path::Path,
    just_opened: bool,
    state: &mut EditorUiState,
) {
    if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        state.catalog_fav_menu = None;
        return;
    }
    let Some(menu) = state.catalog_fav_menu else {
        return;
    };
    let is_fav = state.favorite_furniture.contains(&menu.catalog_id);
    let item_name = catalog
        .furniture_by_catalog(scope, menu.catalog_id)
        .map_or_else(|| format!("가구 #{}", menu.catalog_id), |e| e.name.clone());
    let menu_w = (clamp_font_size(state.font_size_px) * 13.0)
        .round()
        .clamp(176.0, 260.0);
    let mut toggled = false;

    let area_resp = egui::Area::new(egui::Id::new("mp_catalog_fav_menu"))
        .order(egui::Order::Tooltip)
        .fixed_pos(menu.pos)
        .show(ui.ctx(), |ui| {
            catalog_fav_menu_frame().show(ui, |ui| {
                ui.set_min_width(menu_w);
                ui.set_max_width(menu_w + 56.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(&item_name).strong().color(GLASS_TEXT));
                    ui.label(
                        RichText::new(format!("(#{})", menu.catalog_id))
                            .small()
                            .color(GLASS_MUTED),
                    );
                });
                ui.add_space(6.0);
                let (icon, label, color) = if is_fav {
                    (IconKind::Close, "즐겨찾기에서 제거", GLASS_MUTED)
                } else {
                    (IconKind::Star, "즐겨찾기에 추가", GLASS_AMBER)
                };
                if icon_text_full_width_button(ui, false, icon, label, color, "").clicked() {
                    toggled = true;
                }
            });
        });

    if toggled {
        state.toggle_favorite_furniture(menu.catalog_id, presets_root);
        state.catalog_fav_menu = None;
        return;
    }

    if !just_opened && area_resp.response.clicked_elsewhere() {
        state.catalog_fav_menu = None;
    }
}

fn catalog_fav_menu_frame() -> Frame {
    Frame::new()
        .fill(Color32::from_rgba_premultiplied(16, 20, 29, 248))
        .stroke(Stroke::new(1.0, GLASS_ACCENT.gamma_multiply(0.55)))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(8))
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
    let light_str = if entry.has_lighting_asset() {
        " · 광원"
    } else {
        ""
    };
    lines.push(format!(
        "{} · {}{} · 가구 #{} · 아이템 #{}",
        category_label(entry.category),
        dye_str,
        light_str,
        entry.catalog_id,
        entry.item_id
    ));
    lines.push("좌클릭: 배치 고스트 시작 · 우클릭: 즐겨찾기".to_owned());
    lines.join("\n")
}
