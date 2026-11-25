use egui::{Color32, CornerRadius, Frame, Margin, Pos2, Rect, RichText, Stroke, Vec2};

use crate::assets::exd_fast::ExhLang;
use crate::catalog::search::{CatalogQuery, CatalogSort, SpecialFilter};
use crate::catalog::types::{CatalogRole, FurnitureEntry, PlacementCategory, SpecialBehavior};
use crate::catalog::{CatalogLoadState, HousingCatalog};
use crate::i18n::{
    UiLanguage, catalog_sort_label as i18n_catalog_sort_label,
    placement_filter_label as i18n_placement_filter_label, role_label as i18n_role_label,
    special_filter_label as i18n_special_filter_label,
};
use crate::scene::ids::ZoneScope;

use super::icons::{
    IconKind, frameless_icon_button, icon_text_full_width_button, paint_icon,
    selectable_icon_button,
};
use super::{
    CatalogFavMenuState, CatalogFilterKey, EditorUiCommand, EditorUiContext, EditorUiState,
    GLASS_ACCENT, GLASS_AMBER, GLASS_CARD_SELECTED, GLASS_INPUT_STROKE, GLASS_MUTED,
    GLASS_OVERLAY_BG, GLASS_PLACEHOLDER, GLASS_TEXT, clamp_font_size, small_font_size,
};

pub const CATALOG_GRID_SPACING: f32 = 5.0;
const WIDE_CATALOG_THRESHOLD: f32 = 640.0;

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

#[cfg(test)]
pub fn catalog_role_label(role: CatalogRole) -> &'static str {
    i18n_role_label(UiLanguage::Ko, role)
}

#[cfg(test)]
pub fn catalog_sort_label(sort: CatalogSort) -> &'static str {
    i18n_catalog_sort_label(UiLanguage::Ko, sort)
}

pub fn catalog_grid_tile_height(tile_w: f32, font_size_px: f32) -> f32 {
    let small_sz = small_font_size(font_size_px);
    let icon_side = (tile_w - 14.0).clamp(40.0, 54.0);
    (5.0 + icon_side + 4.0 + (small_sz * 2.45).ceil() + 4.0).round()
}

pub(crate) fn catalog_grid_columns(avail_w: f32, font_size_px: f32) -> (usize, f32) {
    let spacing = CATALOG_GRID_SPACING;
    let font_size = clamp_font_size(font_size_px);
    let min_tile_w = (68.0 + font_size * 0.55).round();
    let effective_w = avail_w.max(min_tile_w * 2.0);
    let cols = ((effective_w + spacing) / (min_tile_w + spacing))
        .floor()
        .max(2.0) as usize;
    let tile_w = ((effective_w - spacing * (cols as f32 - 1.0)) / cols as f32).max(68.0);
    (cols, tile_w)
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
    let lang = state.ui_lang;
    let Some(catalog) = data.catalog else {
        state.catalog_fav_menu = None;
        draw_catalog_loading_state(ui, data.catalog_state, lang, commands);
        return;
    };

    let scope = data.session.active_scope();
    refresh_catalog_cache(state, catalog, scope);
    let lang_choices = CatalogLangChoices {
        active_lang: catalog.active_lang,
        available_langs: &catalog.available_langs,
    };
    let wide = ui.available_width() >= WIDE_CATALOG_THRESHOLD;
    let panel_px = super::panel_font_size_px(state.font_size_px);
    let inline_attrs = wide && wide_single_bar_fits(ui.available_width(), panel_px, scope, lang);
    let _ = draw_catalog_toolbar_measured(ui, state, scope, lang_choices, commands);
    refresh_catalog_cache(state, catalog, scope);
    if !inline_attrs {
        ui.add_space(3.0);
        if wide {
            draw_compact_secondary_bar(ui, state);
        } else {
            draw_narrow_result_bar(ui, state);
        }
    }
    ui.add_space(4.0);

    let mut just_opened_fav_menu = false;
    if state.catalog.cached_indices.is_empty() {
        ui.add_space(16.0);
        ui.centered_and_justified(|ui| {
            let empty_msg = if state.catalog.favorites_only {
                lang.pick(
                    "즐겨찾기한 가구가 없습니다.\n가구 항목을 우클릭해 즐겨찾기에 추가하세요.",
                    "No favorite items yet.\nRight-click any item to add it to favorites.",
                    "お気に入りの家具がありません。\n家具を右クリックしてお気に入りに追加してください。",
                )
            } else {
                lang.pick(
                    "조건에 맞는 가구가 없습니다.",
                    "No matching furniture found.",
                    "条件に一致する家具がありません。",
                )
            };
            ui.colored_label(GLASS_MUTED, empty_msg);
        });
    } else {
        let active_ghost_id = data.active_ghost.map(|g| g.catalog_id as u16);
        let right_clicked = draw_catalog_grid(ui, state, data, catalog, active_ghost_id, commands);
        if let Some((catalog_id, pos)) = right_clicked {
            state.catalog_fav_menu = Some(CatalogFavMenuState { catalog_id, pos });
            just_opened_fav_menu = true;
        }
    }

    if state.catalog_fav_menu.is_some() {
        draw_catalog_fav_context_menu(ui, catalog, scope, just_opened_fav_menu, state);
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
        .max((px + 7.0).round().clamp(19.0, 26.0))
        .ceil()
}

fn wide_single_bar_fits(
    avail_w: f32,
    font_size_px: f32,
    scope: ZoneScope,
    lang: UiLanguage,
) -> bool {
    let scale = clamp_font_size(font_size_px) / super::DEFAULT_FONT_SIZE_PX;
    let combo_cnt = if scope == ZoneScope::Interior {
        3.0
    } else {
        2.0
    };
    let attr_w = match lang {
        UiLanguage::En => 192.0,
        UiLanguage::Ja => 180.0,
        UiLanguage::Ko => 160.0,
    };
    let needed = (150.0 + combo_cnt * 96.0 + attr_w + 178.0) * scale.max(1.0);
    avail_w >= needed
}

fn format_result_count(lang: UiLanguage, count: usize) -> String {
    match lang {
        UiLanguage::Ko => format!("결과 {count}개"),
        UiLanguage::En => format!("{count} items"),
        UiLanguage::Ja => format!("{count}件"),
    }
}

fn draw_wide_catalog_bar1(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    scope: ZoneScope,
    lang_choices: CatalogLangChoices<'_>,
    commands: &mut Vec<EditorUiCommand>,
) -> Vec<Rect> {
    let lang = state.ui_lang;
    let panel_px = super::panel_font_size_px(state.font_size_px);
    let avail_w = ui.available_width();
    let gap = 4.0;
    let row_h = catalog_toolbar_row_height(ui, panel_px);
    let scale = panel_px / super::DEFAULT_FONT_SIZE_PX;
    let inline_attrs = wide_single_bar_fits(avail_w, panel_px, scope, lang);
    let lang_w = if lang_choices.available_langs.is_empty() {
        0.0
    } else {
        (panel_px * 3.2 + 16.0).round().clamp(52.0, 68.0)
    };
    let count_w = (70.0 * scale).ceil();
    let right_reserve =
        count_w + gap + row_h + gap + if lang_w > 0.0 { lang_w + gap } else { 0.0 } + 8.0;
    let attr_reserve = if inline_attrs {
        let base = match lang {
            UiLanguage::En => 182.0,
            UiLanguage::Ja => 168.0,
            UiLanguage::Ko => 146.0,
        };
        (base * scale).ceil()
    } else {
        0.0
    };
    let left_budget = (avail_w - right_reserve - attr_reserve).max(180.0);
    let combo_count = if scope == ZoneScope::Interior {
        3.0
    } else {
        2.0
    };
    let clear_reserve = if state.catalog.search.is_empty() {
        0.0
    } else {
        row_h + gap
    };
    let max_combo_for_budget =
        ((left_budget - 110.0 - clear_reserve) / combo_count - gap).max(60.0);
    let combo_w = (left_budget * 0.20)
        .floor()
        .clamp(76.0, 114.0)
        .min(max_combo_for_budget);
    let combos_total = combo_w * combo_count + gap * combo_count;
    let search_w = (left_budget - combos_total - clear_reserve - gap).clamp(96.0, 240.0);

    let mut combo_rects = Vec::with_capacity(3);
    ui.allocate_ui_with_layout(
        Vec2::new(avail_w, row_h),
        egui::Layout::left_to_right(egui::Align::Min),
        |ui| {
            ui.spacing_mut().interact_size.y = row_h;
            ui.spacing_mut().item_spacing.x = gap;

            let resp = ui
                .scope(|ui| {
                    ui.visuals_mut().widgets.inactive.bg_stroke =
                        Stroke::new(1.0, GLASS_INPUT_STROKE);
                    ui.add(
                        egui::TextEdit::singleline(&mut state.catalog.search)
                            .desired_width(search_w)
                            .hint_text(lang.pick(
                                "이름 · 초성(ㅍㅌㅅ) 검색 (Ctrl+F)",
                                "Search furniture... (Ctrl+F)",
                                "家具を検索... (Ctrl+F)",
                            )),
                    )
                })
                .inner;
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
                    lang.pick("검색어 지우기", "Clear search", "検索をクリア"),
                )
                .clicked()
            {
                state.catalog.search.clear();
            }

            combo_rects = draw_catalog_filter_combos(ui, state, scope, combo_w);

            if inline_attrs {
                draw_attribute_filter_chips(ui, state);
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                ui.spacing_mut().interact_size.y = row_h;
                ui.spacing_mut().item_spacing.x = gap;
                ui.allocate_ui_with_layout(
                    Vec2::new(count_w, row_h),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(format_result_count(
                                    lang,
                                    state.catalog.cached_indices.len(),
                                ))
                                .small()
                                .color(GLASS_MUTED),
                            )
                            .truncate(),
                        );
                    },
                );
                draw_catalog_fav_and_lang_controls(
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

fn draw_compact_secondary_bar(ui: &mut egui::Ui, state: &mut EditorUiState) {
    let lang = state.ui_lang;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(4.0, 3.0);
        draw_attribute_filter_chips(ui, state);
        if has_active_filters(&state.catalog)
            && ui
                .small_button(lang.pick("필터 초기화", "Reset Filters", "フィルタ解除"))
                .clicked()
        {
            clear_catalog_filters(&mut state.catalog);
        }
    });
}

fn draw_narrow_result_bar(ui: &mut egui::Ui, state: &mut EditorUiState) {
    let lang = state.ui_lang;
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format_result_count(
                lang,
                state.catalog.cached_indices.len(),
            ))
            .small()
            .color(GLASS_MUTED),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if has_active_filters(&state.catalog)
                && ui
                    .small_button(lang.pick("필터 초기화", "Reset Filters", "フィルタ解除"))
                    .clicked()
            {
                clear_catalog_filters(&mut state.catalog);
            }
        });
    });
}

fn draw_catalog_loading_state(
    ui: &mut egui::Ui,
    load_state: &CatalogLoadState,
    lang: UiLanguage,
    commands: &mut Vec<EditorUiCommand>,
) {
    ui.strong(lang.pick("가구 카탈로그", "Furniture Catalog", "家具カタログ"));
    ui.separator();
    ui.add_space(16.0);
    match load_state {
        CatalogLoadState::Idle | CatalogLoadState::Loading { .. } => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(lang.pick(
                    "FFXIV 7.58 가구 카탈로그 불러오는 중...",
                    "Loading FFXIV 7.58 furniture catalog...",
                    "FFXIV 7.58 家具カタログを読み込み中...",
                ));
            });
            ui.small(lang.pick(
                "게임 클라이언트에서 가구 목록을 불러오고 있습니다.",
                "Reading housing catalog from game client files.",
                "ゲームクライアントから家具一覧を読み込んでいます。",
            ));
        }
        CatalogLoadState::Failed(err) => {
            ui.colored_label(
                GLASS_AMBER,
                lang.pick(
                    "카탈로그 로드 실패",
                    "Catalog load failed",
                    "カタログの読み込みに失敗しました",
                ),
            );
            ui.small(err);
            ui.add_space(6.0);
            if ui
                .button(lang.pick("다시 시도", "Retry", "再試行"))
                .clicked()
            {
                commands.push(EditorUiCommand::RetryCatalogLoad);
            }
        }
        CatalogLoadState::Ready(_) => {
            ui.label(lang.pick(
                "카탈로그 준비 중...",
                "Preparing catalog...",
                "カタログを準備中...",
            ));
        }
    }
}

fn draw_catalog_header(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    lang_choices: CatalogLangChoices<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.ui_lang;
    let panel_px = super::panel_font_size_px(state.font_size_px);
    let row_h = catalog_toolbar_row_height(ui, panel_px);
    let lang_w = 58.0;
    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), row_h),
        egui::Layout::left_to_right(egui::Align::Min),
        |ui| {
            ui.spacing_mut().interact_size.y = row_h;
            ui.strong(lang.pick("카탈로그", "Catalog", "カタログ"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                ui.spacing_mut().interact_size.y = row_h;
                ui.spacing_mut().item_spacing.x = 4.0;
                draw_catalog_fav_and_lang_controls(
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

fn draw_catalog_fav_and_lang_controls(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    lang_choices: CatalogLangChoices<'_>,
    toggle_side: f32,
    lang_w: f32,
    commands: &mut Vec<EditorUiCommand>,
) {
    let ui_lang = state.ui_lang;
    let fav_on = state.catalog.favorites_only;
    let fav_col = if fav_on { GLASS_AMBER } else { GLASS_MUTED };
    if selectable_icon_button(
        ui,
        fav_on,
        IconKind::Star,
        Vec2::splat(toggle_side),
        fav_col,
        ui_lang.pick(
            "즐겨찾기한 가구만 보기 (가구 우클릭으로 추가/제거)",
            "Show favorite items only (right-click item to toggle)",
            "お気に入りのみ表示 (家具を右クリックで切替)",
        ),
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
            })
            .response
            .on_hover_text(ui_lang.pick(
                "게임 데이터 언어 (아이템 · 내장재 이름)",
                "Game data language (item & fixture names)",
                "ゲームデータ言語 (家具・内装名)",
            ));
        if changed && selected_lang != lang_choices.active_lang {
            commands.push(EditorUiCommand::SetCatalogLanguage(selected_lang));
        }
    }
}

fn draw_search_bar(ui: &mut egui::Ui, state: &mut EditorUiState) {
    let lang = state.ui_lang;
    let clear_side = (super::panel_font_size_px(state.font_size_px) + 6.0)
        .round()
        .clamp(17.0, 24.0);
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let w = (ui.available_width()
            - if state.catalog.search.is_empty() {
                0.0
            } else {
                clear_side + 6.0
            })
        .max(80.0);
        let resp = ui
            .scope(|ui| {
                ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0, GLASS_INPUT_STROKE);
                ui.add(
                    egui::TextEdit::singleline(&mut state.catalog.search)
                        .desired_width(w)
                        .hint_text(lang.pick(
                            "이름 · 초성(ㅍㅌㅅ) 검색 (Ctrl+F)",
                            "Search furniture... (Ctrl+F)",
                            "家具を検索... (Ctrl+F)",
                        )),
                )
            })
            .inner;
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
                lang.pick("검색어 지우기", "Clear search", "検索をクリア"),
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

fn draw_role_filter_chips(ui: &mut egui::Ui, state: &mut EditorUiState, _scope: ZoneScope) {
    let lang = state.ui_lang;
    if ui
        .selectable_label(
            state.catalog.role.is_none(),
            RichText::new(lang.pick("전체", "All", "すべて")).small(),
        )
        .clicked()
    {
        state.catalog.role = None;
    }
    for role in CatalogRole::ALL {
        let active = state.catalog.role == Some(role);
        if ui
            .selectable_label(active, RichText::new(i18n_role_label(lang, role)).small())
            .clicked()
        {
            state.catalog.role = if active { None } else { Some(role) };
        }
    }
}

fn draw_attribute_filter_chips(ui: &mut egui::Ui, state: &mut EditorUiState) {
    let lang = state.ui_lang;
    if ui
        .selectable_label(
            state.catalog.has_light_only,
            RichText::new(lang.pick("광원", "Light", "光源")).small(),
        )
        .on_hover_text(lang.pick(
            "빛을 내거나 빛줄기가 들어오는 가구만 보기",
            "Show light sources and lightshaft items only",
            "光源・光の差し込む家具のみ表示",
        ))
        .clicked()
    {
        state.catalog.has_light_only = !state.catalog.has_light_only;
    }
    if ui
        .selectable_label(
            state.catalog.interactive_only,
            RichText::new(lang.pick("상호작용", "Interactive", "ギミック")).small(),
        )
        .on_hover_text(lang.pick(
            "스위치 · 수족관 · 재질 슬롯 등 상호작용 가구만 보기",
            "Show switches, aquariums, display slots, etc.",
            "スイッチ・水槽・スロット対応家具のみ表示",
        ))
        .clicked()
    {
        state.catalog.interactive_only = !state.catalog.interactive_only;
    }
    if ui
        .selectable_label(
            state.catalog.dyeable_only,
            RichText::new(lang.pick("염색", "Dyeable", "染色")).small(),
        )
        .on_hover_text(lang.pick(
            "염색 가능 가구만 보기",
            "Show dyeable furniture only",
            "染色可能な家具のみ表示",
        ))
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
        ((avail_w - gap * 2.0) / 3.0).floor().max(60.0)
    } else {
        ((avail_w - gap) / 2.0).floor().max(60.0)
    };
    let row_h = catalog_toolbar_row_height(ui, super::panel_font_size_px(state.font_size_px));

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
    let lang = state.ui_lang;
    let mut rects = Vec::with_capacity(3);
    let sort_resp = egui::ComboBox::from_id_salt("mp_catalog_sort")
        .width(col_w)
        .truncate()
        .selected_text(RichText::new(i18n_catalog_sort_label(lang, state.catalog.sort)).small())
        .show_ui(ui, |ui| {
            for sort in [
                CatalogSort::PatchNewest,
                CatalogSort::GameDefault,
                CatalogSort::PatchOldest,
            ] {
                ui.selectable_value(
                    &mut state.catalog.sort,
                    sort,
                    i18n_catalog_sort_label(lang, sort),
                );
            }
        })
        .response
        .on_hover_text(lang.pick("카탈로그 정렬 순서", "Catalog sort order", "カタログ並び順"));
    rects.push(sort_resp.rect);

    if scope == ZoneScope::Interior {
        let place_resp = egui::ComboBox::from_id_salt("mp_catalog_placement")
            .width(col_w)
            .truncate()
            .selected_text(
                RichText::new(i18n_placement_filter_label(lang, state.catalog.category)).small(),
            )
            .show_ui(ui, |ui| {
                let choices = [
                    None,
                    Some(PlacementCategory::Floor),
                    Some(PlacementCategory::Table),
                    Some(PlacementCategory::Tabletop),
                    Some(PlacementCategory::WallMounted),
                    Some(PlacementCategory::Rug),
                ];
                for val in choices {
                    ui.selectable_value(
                        &mut state.catalog.category,
                        val,
                        i18n_placement_filter_label(lang, val),
                    );
                }
            })
            .response
            .on_hover_text(lang.pick(
                "배치 위치 필터",
                "Placement type filter",
                "配置タイプフィルタ",
            ));
        rects.push(place_resp.rect);
    }

    let special_resp = egui::ComboBox::from_id_salt("mp_catalog_special")
        .width(col_w)
        .truncate()
        .selected_text(
            RichText::new(i18n_special_filter_label(lang, state.catalog.special)).small(),
        )
        .show_ui(ui, |ui| {
            let choices = [
                None,
                Some(SpecialFilter::AnySpecial),
                Some(SpecialFilter::InteractiveSwitch),
                Some(SpecialFilter::Aquarium),
                Some(SpecialFilter::MaterialSlot),
                Some(SpecialFilter::Vase),
                Some(SpecialFilter::PictureFrame),
                Some(SpecialFilter::BlankPartition),
                Some(SpecialFilter::AnglersCanvas),
                Some(SpecialFilter::Food),
                Some(SpecialFilter::Orchestrion),
                Some(SpecialFilter::NpcPermit),
            ];
            for val in choices {
                ui.selectable_value(
                    &mut state.catalog.special,
                    val,
                    i18n_special_filter_label(lang, val),
                );
            }
        })
        .response
        .on_hover_text(lang.pick(
            "특수 기능 필터",
            "Special feature filter",
            "特殊機能フィルタ",
        ));
    rects.push(special_resp.rect);
    rects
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
    let effective_category = if scope == ZoneScope::Exterior {
        None
    } else {
        state.catalog.category
    };
    let key = CatalogFilterKey {
        lang: catalog.active_lang,
        catalog_len: catalog.furniture.len(),
        scope,
        text: state.catalog.search.clone(),
        role: state.catalog.role,
        category: effective_category,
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
        category: effective_category,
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
    let lang = state.ui_lang;
    let panel_px = super::panel_font_size_px(state.font_size_px);
    let spacing = CATALOG_GRID_SPACING;
    let font_size = clamp_font_size(panel_px);
    let (cols, tile_w) = catalog_grid_columns(ui.available_width(), font_size);
    let tile_h = catalog_grid_tile_height(tile_w, font_size);
    let tile_size = Vec2::new(tile_w, tile_h);
    let total = state.catalog.cached_indices.len();
    let row_count = total.div_ceil(cols);
    let mut right_clicked = None;
    let mut armed_click = false;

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
                                let entry = &entries[entry_idx];
                                let flags = CatalogTileFlags {
                                    armed: active_ghost_id == Some(entry.catalog_id),
                                    favorite: state.favorite_furniture.contains(&entry.catalog_id),
                                };
                                let act = draw_grid_tile(
                                    ui, data, entry, tile_size, flags, font_size, lang,
                                );
                                if act.clicked {
                                    commands.push(EditorUiCommand::ArmPlacementGhost {
                                        catalog_id: entry.catalog_id,
                                        item_id: entry.item_id,
                                    });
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
    if armed_click {
        state.bottom_dock_open = false;
        state.catalog_fav_menu = None;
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
    let bg = if flags.armed {
        GLASS_CARD_SELECTED
    } else if resp.hovered() {
        Color32::from_rgba_unmultiplied(255, 255, 255, 14)
    } else {
        Color32::from_rgba_unmultiplied(255, 255, 255, 4)
    };

    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(7), bg);
    if flags.armed {
        painter.rect_stroke(
            rect,
            CornerRadius::same(7),
            Stroke::new(1.5, GLASS_ACCENT),
            egui::StrokeKind::Inside,
        );
    }

    let icon_side = (tile_size.x - 14.0).clamp(40.0, 54.0);
    let icon_min = Pos2::new(rect.center().x - icon_side * 0.5, rect.top() + 5.0);
    let icon_rect = Rect::from_min_size(icon_min, Vec2::splat(icon_side));
    paint_icon_in_rect(painter, data, entry.icon_id, icon_rect);

    if entry.dye_count > 0 {
        painter.circle_filled(
            Pos2::new(rect.right() - 7.0, rect.top() + 7.0),
            3.0,
            GLASS_ACCENT,
        );
    }
    if !matches!(entry.special, SpecialBehavior::None) {
        painter.circle_filled(
            Pos2::new(rect.left() + 7.0, rect.top() + 7.0),
            3.0,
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

    let resp = resp.on_hover_text(catalog_entry_tooltip(entry, lang));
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
    let lang = state.ui_lang;
    let is_fav = state.favorite_furniture.contains(&menu.catalog_id);
    let fallback_prefix = lang.pick("가구", "Item", "家具");
    let item_name = catalog
        .furniture_by_catalog(scope, menu.catalog_id)
        .map_or_else(
            || format!("{fallback_prefix} #{}", menu.catalog_id),
            |e| e.name.clone(),
        );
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
                });
                ui.add_space(6.0);
                let (icon, label, color) = if is_fav {
                    (
                        IconKind::Close,
                        lang.pick("즐겨찾기에서 제거", "Remove Favorite", "お気に入り解除"),
                        GLASS_MUTED,
                    )
                } else {
                    (
                        IconKind::Star,
                        lang.pick("즐겨찾기에 추가", "Add to Favorites", "お気に入り追加"),
                        GLASS_AMBER,
                    )
                };
                if icon_text_full_width_button(ui, false, icon, label, color, "").clicked() {
                    toggled = true;
                }
            });
        });

    if toggled {
        state.toggle_favorite_furniture(menu.catalog_id);
        state.catalog_fav_menu = None;
        return;
    }

    if !just_opened && area_resp.response.clicked_elsewhere() {
        state.catalog_fav_menu = None;
    }
}

fn catalog_fav_menu_frame() -> Frame {
    Frame::new()
        .fill(GLASS_OVERLAY_BG)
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
    painter.rect_filled(rect, CornerRadius::same(6), GLASS_PLACEHOLDER);
    if icon_id != 0
        && let Some(uv) = data.icon_atlas.request_uv(icon_id, data.frame_index)
    {
        painter.image(data.icon_atlas_texture_id, rect, uv, Color32::WHITE);
    } else {
        painter.circle_filled(
            rect.center(),
            4.0,
            Color32::from_rgba_unmultiplied(120, 134, 158, 90),
        );
    }
}

fn catalog_entry_tooltip(entry: &FurnitureEntry, lang: UiLanguage) -> String {
    let mut lines = vec![entry.name.clone()];
    let dye_str = if entry.dye_count > 0 {
        lang.pick("염색 가능", "Dyeable", "染色可")
    } else {
        lang.pick("염색 불가", "Undyeable", "染色不可")
    };
    let light_str = if entry.has_lighting_asset() {
        lang.pick(" · 광원", " · Light", " · 光源")
    } else {
        ""
    };
    lines.push(format!(
        "{} · {}{}",
        i18n_placement_filter_label(lang, Some(entry.category)),
        dye_str,
        light_str
    ));
    lines.push(
        lang.pick(
            "좌클릭: 배치 고스트 시작 · 우클릭: 즐겨찾기",
            "Left-click: Place item · Right-click: Favorite",
            "左クリック: 配置開始 · 右クリック: お気に入り",
        )
        .to_owned(),
    );
    lines.join("\n")
}
