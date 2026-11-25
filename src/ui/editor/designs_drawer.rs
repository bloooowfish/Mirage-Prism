use egui::{Color32, CornerRadius, RichText, Stroke, Vec2};

use crate::catalog::search::fold_text;
use crate::editor::designs::DesignSummary;
use crate::i18n::UiLanguage;

use super::icons::{IconKind, paint_icon};
use super::{
    EditorUiCommand, EditorUiContext, EditorUiState, GLASS_ACCENT, GLASS_BORDER, GLASS_BTN_BG,
    GLASS_BTN_STROKE, GLASS_CARD_SELECTED, GLASS_DANGER, GLASS_MUTED, GLASS_TEXT, card_frame,
    draw_icon_tile,
};

const CARD_GRID_GAP: f32 = 8.0;
const PREVIEW_ICON_SIDE: f32 = 24.0;

pub fn draw_designs_drawer(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let sel_count = data.session.selection.len();
    draw_designs_toolbar(ui, state, sel_count, commands);
    ui.add_space(6.0);

    let lang = state.ui_lang;
    let query = fold_text(&state.designs.search);
    let filtered: Vec<&DesignSummary> = data
        .designs
        .iter()
        .filter(|d| {
            query.is_empty()
                || fold_text(&d.name).contains(&query)
                || d.id.as_str().contains(&query)
        })
        .collect();

    egui::ScrollArea::vertical()
        .id_salt("mp_designs_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let avail_w = (ui.available_width() - 8.0).max(180.0);
            if data.designs.is_empty() {
                draw_designs_empty_state(ui, avail_w, lang);
                return;
            }
            if filtered.is_empty() {
                ui.add_space(12.0);
                ui.colored_label(
                    GLASS_MUTED,
                    lang.pick(
                        "검색 조건과 일치하는 디자인이 없습니다.",
                        "No custom designs match your search.",
                        "検索条件に一致するデザインがありません。",
                    ),
                );
                return;
            }

            let panel_px = super::panel_font_size_px(state.font_size_px);
            let min_card_w = (196.0 + (panel_px - 12.0).max(0.0) * 8.0).clamp(196.0, 244.0);
            let cols = ((avail_w + CARD_GRID_GAP) / (min_card_w + CARD_GRID_GAP))
                .floor()
                .clamp(1.0, 4.0) as usize;
            let card_w = ((avail_w - CARD_GRID_GAP * (cols - 1) as f32) / cols as f32)
                .floor()
                .max(150.0);

            ui.spacing_mut().item_spacing.y = CARD_GRID_GAP;
            for row in filtered.chunks(cols) {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = CARD_GRID_GAP;
                    for &summary in row {
                        ui.allocate_ui_with_layout(
                            Vec2::new(card_w, 0.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.set_width(card_w);
                                ui.set_max_width(card_w);
                                draw_design_card(
                                    ui, card_w, summary, sel_count, state, data, commands,
                                );
                            },
                        );
                    }
                });
            }
        });
}

fn draw_designs_toolbar(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    sel_count: usize,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.ui_lang;
    let avail_w = ui.available_width().max(200.0);
    let save_lbl = match lang {
        UiLanguage::Ko => format!("선택 저장 ({sel_count}개)"),
        UiLanguage::En => format!("Save Selection ({sel_count})"),
        UiLanguage::Ja => format!("選択を保存 ({sel_count}個)"),
    };
    let name_hint = lang.pick(
        "디자인 이름 입력...",
        "Design name...",
        "デザイン名を入力...",
    );
    let search_hint = lang.pick("디자인 검색...", "Search designs...", "デザイン検索...");
    let row_h = (super::panel_font_size_px(state.font_size_px) + 7.0)
        .round()
        .clamp(19.0, 26.0);
    let btn_font = ui
        .style()
        .text_styles
        .get(&egui::TextStyle::Button)
        .cloned()
        .unwrap_or_else(|| {
            egui::FontId::proportional(super::panel_font_size_px(state.font_size_px))
        });
    let measured_save_w = ui
        .painter()
        .layout_no_wrap(save_lbl.clone(), btn_font, GLASS_TEXT)
        .size()
        .x
        .ceil()
        + 22.0;
    let mut submit_save = false;

    let stacked = avail_w < measured_save_w + 320.0;
    if stacked {
        ui.allocate_ui_with_layout(
            Vec2::new(avail_w, row_h),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_max_width(avail_w);
                ui.spacing_mut().item_spacing.x = 6.0;
                let save_w = measured_save_w.min((avail_w * 0.48).max(90.0));
                let input_w = (avail_w - save_w - 18.0).max(80.0);
                let name_resp = ui.add(
                    egui::TextEdit::singleline(&mut state.designs.new_name)
                        .desired_width(input_w)
                        .hint_text(name_hint),
                );
                if state.designs.focus_new_name {
                    name_resp.request_focus();
                    state.designs.focus_new_name = false;
                }
                if name_resp.lost_focus()
                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
                    && sel_count > 0
                {
                    submit_save = true;
                }
                if draw_save_selection_button(
                    ui,
                    &save_lbl,
                    Vec2::new(save_w, row_h),
                    sel_count > 0,
                    lang,
                )
                .clicked()
                {
                    submit_save = true;
                }
            },
        );
        ui.add_space(4.0);
        ui.add(
            egui::TextEdit::singleline(&mut state.designs.search)
                .desired_width((avail_w - 12.0).max(80.0))
                .hint_text(search_hint),
        );
    } else {
        ui.allocate_ui_with_layout(
            Vec2::new(avail_w, row_h),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_max_width(avail_w);
                ui.spacing_mut().item_spacing.x = 6.0;
                let save_w = measured_save_w;
                let search_w = ((avail_w - save_w) * 0.34).clamp(110.0, 190.0);
                let name_w = (avail_w - save_w - search_w - 36.0).max(100.0);
                let name_resp = ui.add(
                    egui::TextEdit::singleline(&mut state.designs.new_name)
                        .desired_width(name_w)
                        .hint_text(name_hint),
                );
                if state.designs.focus_new_name {
                    name_resp.request_focus();
                    state.designs.focus_new_name = false;
                }
                if name_resp.lost_focus()
                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
                    && sel_count > 0
                {
                    submit_save = true;
                }
                if draw_save_selection_button(
                    ui,
                    &save_lbl,
                    Vec2::new(save_w, row_h),
                    sel_count > 0,
                    lang,
                )
                .clicked()
                {
                    submit_save = true;
                }
                ui.add(
                    egui::TextEdit::singleline(&mut state.designs.search)
                        .desired_width(search_w)
                        .hint_text(search_hint),
                );
            },
        );
    }

    if submit_save && sel_count > 0 {
        let name = state.designs.new_name.trim().to_owned();
        commands.push(EditorUiCommand::SaveCustomDesign { name });
        state.designs.new_name.clear();
    }
}

fn draw_save_selection_button(
    ui: &mut egui::Ui,
    label: &str,
    size: Vec2,
    enabled: bool,
    lang: UiLanguage,
) -> egui::Response {
    let btn = egui::Button::new(RichText::new(label).strong().color(if enabled {
        Color32::WHITE
    } else {
        GLASS_MUTED
    }))
    .fill(if enabled {
        GLASS_CARD_SELECTED
    } else {
        GLASS_BTN_BG.gamma_multiply(0.6)
    })
    .stroke(Stroke::new(
        1.0,
        if enabled { GLASS_ACCENT } else { GLASS_BORDER },
    ))
    .corner_radius(CornerRadius::same(5))
    .min_size(size);
    let tip = lang.pick(
        "현재 씬에서 선택한 가구 조합을 새 디자인으로 저장",
        "Save currently selected furniture as a reusable custom design",
        "現在選択中の家具の組み合わせを新しいデザインとして保存",
    );
    ui.add_enabled(enabled, btn)
        .on_hover_text(tip)
        .on_disabled_hover_text(lang.pick(
            "씬에서 가구를 1개 이상 선택하면 저장할 수 있습니다.",
            "Select at least 1 furniture item in the scene to save.",
            "シーンで家具を1つ以上選択すると保存できます。",
        ))
}

fn draw_designs_empty_state(ui: &mut egui::Ui, avail_w: f32, lang: UiLanguage) {
    card_frame(false).show(ui, |ui| {
        ui.set_width((avail_w - 18.0).max(140.0));
        ui.horizontal(|ui| {
            let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(22.0), egui::Sense::hover());
            paint_icon(ui.painter(), icon_rect, IconKind::Designs, GLASS_ACCENT);
            ui.label(
                RichText::new(lang.pick(
                    "저장된 조합 가구 디자인이 없습니다",
                    "No Custom Designs Yet",
                    "保存されたカスタムデザインはありません",
                ))
                .strong()
                .color(GLASS_TEXT),
            );
        });
        ui.add_space(4.0);
        ui.add(
            egui::Label::new(
                RichText::new(lang.pick(
                    "씬에서 가구를 선택한 뒤 위 입력칸에 이름을 적고 '선택 저장'을 눌러 나만의 조합 가구를 만들어 보세요.",
                    "Select furniture in the scene, enter a name above, and click 'Save Selection' to create your own reusable build.",
                    "シーンで家具を選択し、上の入力欄に名前を入れて「選択を保存」を押すと組み合わせ家具を作成できます。",
                ))
                .color(GLASS_MUTED),
            )
            .wrap(),
        );
    });
}

fn draw_design_card(
    ui: &mut egui::Ui,
    card_w: f32,
    summary: &DesignSummary,
    sel_count: usize,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.ui_lang;
    let is_armed = data
        .armed_design_info
        .is_some_and(|(name, count)| name == summary.name && count == summary.item_count);
    let frame = card_frame(is_armed);
    let inner_w = (card_w - frame.total_margin().sum().x).max(120.0);

    frame.show(ui, |ui| {
        ui.set_width(inner_w);
        ui.set_max_width(inner_w);
        draw_design_preview_row(ui, inner_w, summary, lang, data);
        ui.add_space(4.0);
        draw_design_title_or_rename(ui, inner_w, summary, state, commands);
        ui.add_space(5.0);
        draw_design_card_actions(ui, inner_w, summary, sel_count, state, commands);
    });
}

fn draw_design_preview_row(
    ui: &mut egui::Ui,
    inner_w: f32,
    summary: &DesignSummary,
    lang: UiLanguage,
    data: &mut EditorUiContext<'_>,
) {
    let badge = match lang {
        UiLanguage::Ko => format!("{}개 · 그룹", summary.item_count),
        UiLanguage::En => format!("{} · Group", summary.item_count),
        UiLanguage::Ja => format!("{}個・グループ", summary.item_count),
    };
    ui.allocate_ui_with_layout(
        Vec2::new(inner_w, PREVIEW_ICON_SIDE),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_max_width(inner_w);
            ui.spacing_mut().item_spacing.x = 4.0;
            let max_icons = summary.preview_catalog_ids.len().min(4);
            for &cid in &summary.preview_catalog_ids[..max_icons] {
                let icon_id = data
                    .catalog
                    .and_then(|c| c.furniture_by_catalog(summary.scope, cid))
                    .map(|e| e.icon_id)
                    .unwrap_or(0);
                draw_icon_tile(
                    ui,
                    data.icon_atlas,
                    data.icon_atlas_texture_id,
                    data.frame_index,
                    icon_id,
                    Vec2::splat(PREVIEW_ICON_SIDE),
                );
            }
            if max_icons == 0 {
                let (rect, _) =
                    ui.allocate_exact_size(Vec2::splat(PREVIEW_ICON_SIDE), egui::Sense::hover());
                paint_icon(
                    ui.painter(),
                    rect.shrink(4.0),
                    IconKind::Designs,
                    GLASS_MUTED,
                );
            }
            let rem_w = ui.available_width().max(12.0);
            let (badge_rect, _) =
                ui.allocate_exact_size(Vec2::new(rem_w, PREVIEW_ICON_SIDE), egui::Sense::hover());
            let small_font = ui
                .style()
                .text_styles
                .get(&egui::TextStyle::Small)
                .cloned()
                .unwrap_or_else(|| egui::FontId::proportional(12.0));
            let galley = ui.painter().layout_no_wrap(badge, small_font, GLASS_ACCENT);
            let text_x = (badge_rect.right() - galley.size().x).max(badge_rect.left());
            let text_y = badge_rect.center().y - galley.size().y * 0.5;
            ui.painter().with_clip_rect(badge_rect).galley(
                egui::Pos2::new(text_x, text_y),
                galley,
                GLASS_ACCENT,
            );
        },
    );
}

fn draw_design_title_or_rename(
    ui: &mut egui::Ui,
    inner_w: f32,
    summary: &DesignSummary,
    state: &mut EditorUiState,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.ui_lang;
    let is_renaming = state.designs.rename_id.as_ref() == Some(&summary.id);
    if !is_renaming {
        ui.add(
            egui::Label::new(RichText::new(&summary.name).strong().color(GLASS_TEXT)).truncate(),
        )
        .on_hover_text(&summary.name);
        return;
    }
    let avail_w = inner_w;
    let mut submit = false;
    let mut cancel = false;
    let resp = ui.add(
        egui::TextEdit::singleline(&mut state.designs.rename_buffer)
            .desired_width((avail_w - 10.0).max(60.0))
            .hint_text(lang.pick("새 이름...", "New name...", "新しい名前...")),
    );
    if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        submit = true;
    }
    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        cancel = true;
    }
    ui.add_space(3.0);
    let half_w = ((avail_w - 4.0) * 0.5).floor().max(40.0);
    let rem_w = (avail_w - 4.0 - half_w).max(40.0);
    let btn_h = (super::panel_font_size_px(state.font_size_px) + 6.0)
        .round()
        .clamp(18.0, 24.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let ok_btn = egui::Button::new(RichText::new(lang.pick("저장", "Save", "保存")).small())
            .fill(GLASS_CARD_SELECTED)
            .stroke(Stroke::new(1.0, GLASS_ACCENT))
            .corner_radius(CornerRadius::same(4))
            .min_size(Vec2::new(half_w, btn_h));
        if ui.add(ok_btn).clicked() {
            submit = true;
        }
        let cancel_btn =
            egui::Button::new(RichText::new(lang.pick("취소", "Cancel", "キャンセル")).small())
                .fill(GLASS_BTN_BG)
                .stroke(Stroke::new(1.0, GLASS_BTN_STROKE))
                .corner_radius(CornerRadius::same(4))
                .min_size(Vec2::new(rem_w, btn_h));
        if ui.add(cancel_btn).clicked() {
            cancel = true;
        }
    });
    if submit {
        let trimmed = state.designs.rename_buffer.trim().to_owned();
        if !trimmed.is_empty() {
            commands.push(EditorUiCommand::RenameCustomDesign {
                id: summary.id.clone(),
                new_name: trimmed,
            });
        }
        state.designs.rename_id = None;
    } else if cancel {
        state.designs.rename_id = None;
    }
}

fn draw_design_card_actions(
    ui: &mut egui::Ui,
    inner_w: f32,
    summary: &DesignSummary,
    sel_count: usize,
    state: &mut EditorUiState,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.ui_lang;
    let avail_w = inner_w;
    let gap = 4.0;
    let half_w = ((avail_w - gap) * 0.5).floor().max(48.0);
    let rem_w = (avail_w - gap - half_w).max(48.0);
    let btn_h = (super::panel_font_size_px(state.font_size_px) + 6.0)
        .round()
        .clamp(18.0, 24.0);

    if state.designs.confirm_delete_id.as_ref() == Some(&summary.id) {
        ui.label(
            RichText::new(lang.pick(
                "이 디자인을 삭제할까요?",
                "Delete this design?",
                "このデザインを削除しますか？",
            ))
            .small()
            .color(GLASS_DANGER),
        );
        ui.add_space(3.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            let confirm_btn = egui::Button::new(
                RichText::new(lang.pick("확인", "Confirm", "確認"))
                    .small()
                    .strong()
                    .color(GLASS_DANGER),
            )
            .fill(Color32::from_rgba_unmultiplied(88, 32, 38, 225))
            .stroke(Stroke::new(1.0, GLASS_DANGER))
            .corner_radius(CornerRadius::same(4))
            .min_size(Vec2::new(half_w, btn_h));
            if ui.add(confirm_btn).clicked() {
                commands.push(EditorUiCommand::DeleteCustomDesign(summary.id.clone()));
                state.designs.confirm_delete_id = None;
            }
            let cancel_btn =
                egui::Button::new(RichText::new(lang.pick("취소", "Cancel", "キャンセル")).small())
                    .fill(GLASS_BTN_BG)
                    .stroke(Stroke::new(1.0, GLASS_BTN_STROKE))
                    .corner_radius(CornerRadius::same(4))
                    .min_size(Vec2::new(rem_w, btn_h));
            if ui.add(cancel_btn).clicked() {
                state.designs.confirm_delete_id = None;
            }
        });
        return;
    }

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        let place_btn = egui::Button::new(
            RichText::new(lang.pick("배치", "Place", "配置"))
                .small()
                .strong()
                .color(Color32::WHITE),
        )
        .fill(GLASS_CARD_SELECTED)
        .stroke(Stroke::new(1.0, GLASS_ACCENT))
        .corner_radius(CornerRadius::same(4))
        .min_size(Vec2::new(half_w, btn_h));
        if ui
            .add(place_btn)
            .on_hover_text(lang.pick(
                "3D 고스트로 이 디자인 배치 (그룹 유지)",
                "Place this design with 3D ghost preview (keeps group)",
                "3Dゴーストでこのデザインを配置 (グループ維持)",
            ))
            .clicked()
        {
            commands.push(EditorUiCommand::ArmDesignGhost(summary.id.clone()));
            state.bottom_dock_open = false;
            state.catalog_fav_menu = None;
        }

        let ow_enabled = sel_count > 0;
        let ow_btn = egui::Button::new(
            RichText::new(lang.pick("덮어쓰기", "Overwrite", "上書き"))
                .small()
                .color(if ow_enabled { GLASS_TEXT } else { GLASS_MUTED }),
        )
        .fill(GLASS_BTN_BG)
        .stroke(Stroke::new(
            1.0,
            if ow_enabled {
                GLASS_BTN_STROKE
            } else {
                GLASS_BORDER
            },
        ))
        .corner_radius(CornerRadius::same(4))
        .min_size(Vec2::new(rem_w, btn_h));
        if ui
            .add_enabled(ow_enabled, ow_btn)
            .on_hover_text(lang.pick(
                "현재 선택한 가구 조합으로 이 디자인 덮어쓰기",
                "Overwrite this design with current selection",
                "現在の選択内容でこのデザインを上書き",
            ))
            .clicked()
        {
            commands.push(EditorUiCommand::OverwriteCustomDesign(summary.id.clone()));
        }
    });

    ui.add_space(3.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        let ren_btn =
            egui::Button::new(RichText::new(lang.pick("이름 변경", "Rename", "名前変更")).small())
                .fill(GLASS_BTN_BG)
                .stroke(Stroke::new(1.0, GLASS_BTN_STROKE))
                .corner_radius(CornerRadius::same(4))
                .min_size(Vec2::new(half_w, btn_h));
        if ui.add(ren_btn).clicked() {
            state.designs.rename_id = Some(summary.id.clone());
            state.designs.rename_buffer = summary.name.clone();
            state.designs.confirm_delete_id = None;
        }

        let del_btn = egui::Button::new(
            RichText::new(lang.pick("삭제", "Delete", "削除"))
                .small()
                .color(GLASS_DANGER),
        )
        .fill(Color32::from_rgba_unmultiplied(64, 28, 34, 190))
        .stroke(Stroke::new(
            1.0,
            Color32::from_rgba_unmultiplied(235, 92, 92, 95),
        ))
        .corner_radius(CornerRadius::same(4))
        .min_size(Vec2::new(rem_w, btn_h));
        if ui.add(del_btn).clicked() {
            state.designs.confirm_delete_id = Some(summary.id.clone());
            state.designs.rename_id = None;
        }
    });
}
