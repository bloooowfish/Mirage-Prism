use egui::{
    Color32, CornerRadius, PopupCloseBehavior, Pos2, Rect, RichText, Sense, Stroke, StrokeKind,
    Vec2,
};

use crate::catalog::search::fold_text;
use crate::editor::designs::DesignSummary;
use crate::i18n::UiLanguage;

use super::icons::{IconKind, paint_icon};
use super::theme::{self, ButtonTone, Thumb};
use super::{EditorUiCommand, EditorUiContext, EditorUiState, draw_icon_tile};

const CARD_GRID_GAP: f32 = theme::sp::M;
const PREVIEW_ICON_SIDE: f32 = theme::thumb(Thumb::Card);

#[derive(Clone, Copy)]
struct DesignCardLayout {
    card_w: f32,
    inner_h: f32,
    title_row_h: f32,
}

enum DesignCardMode {
    Normal { is_armed: bool },
    Renaming { submit: bool, cancel: bool },
    ConfirmingDelete,
}

pub fn draw_designs_drawer(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let sel_count = data.session.selection.len();
    draw_designs_toolbar(ui, state, sel_count, commands);
    ui.add_space(theme::sp::M);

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

    if data.designs.is_empty() {
        egui::ScrollArea::vertical()
            .id_salt("mp_designs_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                draw_designs_empty_state(ui, lang);
            });
        return;
    }

    if filtered.is_empty() {
        egui::ScrollArea::vertical()
            .id_salt("mp_designs_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let clear_lbl = lang.pick("검색 초기화", "Clear Search", "検索をクリア");
                let clicked = ui
                    .scope(|ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                        theme::empty_state(
                            ui,
                            IconKind::Search,
                            lang.pick(
                                "검색 조건과 일치하는 디자인이 없습니다.",
                                "No custom designs match your search.",
                                "検索条件に一致するデザインがありません。",
                            ),
                            Some(clear_lbl),
                        )
                    })
                    .inner;
                if clicked {
                    state.designs.search.clear();
                }
            });
        return;
    }

    let ctrl_h = theme::control_h(ui);
    let title_row_h = (ui.text_style_height(&egui::TextStyle::Body) + theme::sp::S)
        .ceil()
        .max(ctrl_h);
    let card_inner_h = PREVIEW_ICON_SIDE + theme::sp::S + title_row_h + theme::sp::S + ctrl_h;
    let card_h = card_inner_h + theme::sp::S * 2.0 + 2.0;

    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = CARD_GRID_GAP;
        let avail_w = (ui.available_width() - theme::sp::L).max(180.0);
        let panel_px = super::panel_font_size_px(state.font_size_px);
        let min_card_w = (196.0 + (panel_px - 12.0).max(0.0) * 8.0).clamp(196.0, 244.0);
        let cols = ((avail_w + CARD_GRID_GAP) / (min_card_w + CARD_GRID_GAP))
            .floor()
            .clamp(1.0, 4.0) as usize;
        let card_w = ((avail_w - CARD_GRID_GAP * (cols - 1) as f32) / cols as f32)
            .floor()
            .max(150.0);
        let row_count = filtered.len().div_ceil(cols);

        let layout = DesignCardLayout {
            card_w,
            inner_h: card_inner_h,
            title_row_h,
        };

        egui::ScrollArea::vertical()
            .id_salt("mp_designs_scroll")
            .auto_shrink([false, false])
            .show_rows(ui, card_h, row_count, |ui, row_range| {
                for row_idx in row_range {
                    let start = row_idx * cols;
                    let end = (start + cols).min(filtered.len());
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = CARD_GRID_GAP;
                        for &summary in &filtered[start..end] {
                            ui.allocate_ui_with_layout(
                                Vec2::new(card_w, card_h),
                                egui::Layout::top_down(egui::Align::Min),
                                |ui| {
                                    ui.set_width(card_w);
                                    ui.set_max_width(card_w);
                                    draw_design_card(
                                        ui, layout, summary, sel_count, state, data, commands,
                                    );
                                },
                            );
                        }
                    });
                }
            });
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
    let ctrl_h = theme::control_h(ui);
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
        .layout_no_wrap(save_lbl.clone(), btn_font, theme::GLASS_TEXT)
        .size()
        .x
        .ceil()
        + theme::sp::L * 2.0;

    let mut submit_save = false;
    let stacked = avail_w < measured_save_w + 320.0;

    ui.scope(|ui| {
        theme::apply_recessed_input_visuals(ui);
        ui.spacing_mut().interact_size.y = ctrl_h;
        if stacked {
            ui.allocate_ui_with_layout(
                Vec2::new(avail_w, ctrl_h),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_max_width(avail_w);
                    ui.spacing_mut().item_spacing.x = theme::sp::M;
                    let save_w = measured_save_w.min((avail_w * 0.48).max(90.0));
                    let input_w = (avail_w - save_w - theme::sp::XL - theme::sp::M).max(80.0);
                    submit_save = draw_new_design_input(ui, state, input_w, name_hint, sel_count);
                    if draw_save_selection_button(ui, &save_lbl, sel_count > 0, lang).clicked() {
                        submit_save = true;
                    }
                },
            );
            ui.add_space(theme::sp::S);
            ui.add(
                egui::TextEdit::singleline(&mut state.designs.search)
                    .desired_width((avail_w - theme::sp::XL).max(80.0))
                    .hint_text(search_hint),
            );
        } else {
            ui.allocate_ui_with_layout(
                Vec2::new(avail_w, ctrl_h),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_max_width(avail_w);
                    ui.spacing_mut().item_spacing.x = theme::sp::M;
                    let search_w = ((avail_w - measured_save_w) * 0.34).clamp(110.0, 190.0);
                    let name_w = (avail_w - measured_save_w - search_w - 36.0).max(100.0);
                    submit_save = draw_new_design_input(ui, state, name_w, name_hint, sel_count);
                    if draw_save_selection_button(ui, &save_lbl, sel_count > 0, lang).clicked() {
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
    });

    if submit_save && sel_count > 0 {
        let name = state.designs.new_name.trim().to_owned();
        commands.push(EditorUiCommand::SaveCustomDesign { name });
        state.designs.new_name.clear();
    }
}

fn draw_new_design_input(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    width: f32,
    hint: &str,
    sel_count: usize,
) -> bool {
    let resp = ui.add(
        egui::TextEdit::singleline(&mut state.designs.new_name)
            .desired_width(width)
            .hint_text(hint),
    );
    if state.designs.focus_new_name {
        resp.request_focus();
        state.designs.focus_new_name = false;
    }
    resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && sel_count > 0
}

fn draw_save_selection_button(
    ui: &mut egui::Ui,
    label: &str,
    enabled: bool,
    lang: UiLanguage,
) -> egui::Response {
    let tip = if enabled {
        lang.pick(
            "현재 씬에서 선택한 가구 조합을 새 디자인으로 저장",
            "Save currently selected furniture as a reusable custom design",
            "現在選択中の家具の組み合わせを新しいデザインとして保存",
        )
    } else {
        lang.pick(
            "씬에서 가구를 1개 이상 선택하면 저장할 수 있습니다.",
            "Select at least 1 furniture item in the scene to save.",
            "シーンで家具を1つ以上選択すると保存できます。",
        )
    };
    let resp = theme::toned_button(ui, label, ButtonTone::Primary, false, enabled);
    if enabled {
        resp.on_hover_text(tip)
    } else {
        resp.on_disabled_hover_text(tip)
    }
}

fn draw_designs_empty_state(ui: &mut egui::Ui, lang: UiLanguage) {
    let msg = lang.pick(
        "저장된 디자인이 없습니다.\n가구를 선택한 뒤 저장하세요.",
        "No custom designs yet.\nSelect furniture to save.",
        "デザインがありません。\n家具を選択して保存できます。",
    );
    ui.scope(|ui| {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        theme::empty_state(ui, IconKind::Designs, msg, None);
    });
}

fn draw_design_card(
    ui: &mut egui::Ui,
    layout: DesignCardLayout,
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
    let frame = if is_armed {
        theme::selected_section_frame()
    } else {
        theme::section_frame()
    };
    let inner_w = (layout.card_w - frame.total_margin().sum().x).max(120.0);

    let frame_resp = frame.show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.set_width(inner_w);
        ui.set_max_width(inner_w);
        ui.set_min_height(layout.inner_h);

        draw_design_preview_row(ui, inner_w, summary, lang, data);
        ui.add_space(theme::sp::S);

        let is_renaming = state.designs.rename_id.as_ref() == Some(&summary.id);
        let is_confirming_delete = state.designs.confirm_delete_id.as_ref() == Some(&summary.id);
        let (rename_submit, rename_cancel) = ui
            .allocate_ui_with_layout(
                Vec2::new(inner_w, layout.title_row_h),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    draw_design_middle_row(
                        ui,
                        inner_w,
                        summary,
                        is_renaming,
                        is_confirming_delete,
                        state,
                    )
                },
            )
            .inner;

        ui.add_space(theme::sp::S);
        let mode = if is_renaming {
            DesignCardMode::Renaming {
                submit: rename_submit,
                cancel: rename_cancel,
            }
        } else if is_confirming_delete {
            DesignCardMode::ConfirmingDelete
        } else {
            DesignCardMode::Normal { is_armed }
        };
        draw_design_card_actions(ui, summary, sel_count, mode, state, commands);
    });
    if is_armed {
        theme::paint_left_accent_bar(ui.painter(), frame_resp.response.rect, theme::GLASS_ACCENT);
    }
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
            ui.spacing_mut().item_spacing.x = theme::sp::S;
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
                    ui.allocate_exact_size(Vec2::splat(PREVIEW_ICON_SIDE), Sense::hover());
                paint_icon(
                    ui.painter(),
                    rect.shrink(theme::sp::S),
                    IconKind::Designs,
                    theme::GLASS_MUTED,
                );
            }
            let rem_w = ui.available_width().max(12.0);
            let (badge_rect, _) =
                ui.allocate_exact_size(Vec2::new(rem_w, PREVIEW_ICON_SIDE), Sense::hover());
            let small_font = ui
                .style()
                .text_styles
                .get(&egui::TextStyle::Small)
                .cloned()
                .unwrap_or_else(|| egui::FontId::proportional(11.0));
            let galley = ui
                .painter()
                .layout_no_wrap(badge, small_font, theme::GLASS_MUTED);
            let text_x = (badge_rect.right() - galley.size().x).max(badge_rect.left());
            let text_y = badge_rect.center().y - galley.size().y * 0.5;
            ui.painter().with_clip_rect(badge_rect).galley(
                Pos2::new(text_x, text_y),
                galley,
                theme::GLASS_MUTED,
            );
        },
    );
}

fn draw_design_middle_row(
    ui: &mut egui::Ui,
    inner_w: f32,
    summary: &DesignSummary,
    is_renaming: bool,
    is_confirming_delete: bool,
    state: &mut EditorUiState,
) -> (bool, bool) {
    let lang = state.ui_lang;
    if is_renaming {
        let mut submit = false;
        let mut cancel = false;
        ui.scope(|ui| {
            theme::apply_recessed_input_visuals(ui);
            let resp = ui.add(
                egui::TextEdit::singleline(&mut state.designs.rename_buffer)
                    .desired_width((inner_w - theme::sp::L).max(60.0))
                    .hint_text(lang.pick("새 이름...", "New name...", "新しい名前...")),
            );
            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                submit = true;
            }
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                cancel = true;
            }
        });
        return (submit, cancel);
    }

    if is_confirming_delete {
        ui.add(
            egui::Label::new(
                RichText::new(lang.pick(
                    "이 디자인을 삭제할까요?",
                    "Delete this design?",
                    "このデザインを削除しますか？",
                ))
                .small()
                .color(theme::GLASS_DANGER),
            )
            .truncate(),
        );
        return (false, false);
    }

    ui.add(
        egui::Label::new(
            RichText::new(&summary.name)
                .strong()
                .color(theme::GLASS_TEXT),
        )
        .truncate(),
    )
    .on_hover_text(&summary.name);
    (false, false)
}

fn draw_design_card_actions(
    ui: &mut egui::Ui,
    summary: &DesignSummary,
    sel_count: usize,
    mode: DesignCardMode,
    state: &mut EditorUiState,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.ui_lang;
    let is_armed = match mode {
        DesignCardMode::Renaming {
            mut submit,
            mut cancel,
        } => {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = theme::sp::S;
                if theme::toned_button(
                    ui,
                    lang.pick("저장", "Save", "保存"),
                    ButtonTone::Primary,
                    false,
                    true,
                )
                .clicked()
                {
                    submit = true;
                }
                if theme::toned_button(
                    ui,
                    lang.pick("취소", "Cancel", "キャンセル"),
                    ButtonTone::Secondary,
                    false,
                    true,
                )
                .clicked()
                {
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
            return;
        }
        DesignCardMode::ConfirmingDelete => {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = theme::sp::S;
                if theme::toned_button(
                    ui,
                    lang.pick("확인", "Confirm", "確認"),
                    ButtonTone::Danger,
                    false,
                    true,
                )
                .clicked()
                {
                    commands.push(EditorUiCommand::DeleteCustomDesign(summary.id.clone()));
                    state.designs.confirm_delete_id = None;
                }
                if theme::toned_button(
                    ui,
                    lang.pick("취소", "Cancel", "キャンセル"),
                    ButtonTone::Secondary,
                    false,
                    true,
                )
                .clicked()
                {
                    state.designs.confirm_delete_id = None;
                }
            });
            return;
        }
        DesignCardMode::Normal { is_armed } => is_armed,
    };

    let mut place_clicked = false;
    egui::Sides::new().show(
        ui,
        |ui| {
            let place_resp = theme::toned_button(
                ui,
                lang.pick("배치", "Place", "配置"),
                ButtonTone::Primary,
                is_armed,
                true,
            )
            .on_hover_text(lang.pick(
                "3D 고스트로 이 디자인 배치 (그룹 유지)",
                "Place this design with 3D ghost preview (keeps group)",
                "3Dゴーストでこのデザインを配置 (グループ維持)",
            ));
            place_clicked = place_resp.clicked();
        },
        |ui| {
            draw_design_overflow_menu(ui, summary, sel_count, state, commands);
        },
    );
    if place_clicked {
        commands.push(EditorUiCommand::ArmDesignGhost(summary.id.clone()));
        state.bottom_dock_open = false;
        state.catalog_fav_menu = None;
    }
}

fn draw_design_overflow_menu(
    ui: &mut egui::Ui,
    summary: &DesignSummary,
    sel_count: usize,
    state: &mut EditorUiState,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.ui_lang;
    let menu_id = ui.make_persistent_id(("mp_design_more_menu", &summary.id));
    let more_resp = theme::icon_btn(
        ui,
        IconKind::MoreHoriz,
        ButtonTone::Ghost,
        true,
        lang.pick("디자인 작업", "Design actions", "デザイン操作"),
    );
    if more_resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(menu_id));
    }

    egui::popup_below_widget(
        ui,
        menu_id,
        &more_resp,
        PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            ui.set_min_width(148.0);
            ui.spacing_mut().item_spacing.y = theme::sp::XS;
            let ow_enabled = sel_count > 0;
            let ow_resp = draw_popup_action_item(
                ui,
                IconKind::Export,
                lang.pick("덮어쓰기", "Overwrite", "上書き"),
                ow_enabled,
                false,
            )
            .on_hover_text(lang.pick(
                "현재 선택한 가구 조합으로 이 디자인 덮어쓰기",
                "Overwrite this design with current selection",
                "現在の選択内容でこのデザインを上書き",
            ))
            .on_disabled_hover_text(lang.pick(
                "씬에서 가구를 1개 이상 선택해야 덮어쓸 수 있습니다.",
                "Select at least 1 furniture item to overwrite.",
                "上書きするにはシーンで家具を1つ以上選択してください。",
            ));
            if ow_resp.clicked() {
                commands.push(EditorUiCommand::OverwriteCustomDesign(summary.id.clone()));
                ui.memory_mut(|m| m.close_popup());
            }

            if draw_popup_action_item(
                ui,
                IconKind::Designs,
                lang.pick("이름 변경", "Rename", "名前変更"),
                true,
                false,
            )
            .clicked()
            {
                state.designs.rename_id = Some(summary.id.clone());
                state.designs.rename_buffer = summary.name.clone();
                state.designs.confirm_delete_id = None;
                ui.memory_mut(|m| m.close_popup());
            }

            theme::hairline(ui);

            if draw_popup_action_item(
                ui,
                IconKind::Trash,
                lang.pick("삭제", "Delete", "削除"),
                true,
                true,
            )
            .clicked()
            {
                state.designs.confirm_delete_id = Some(summary.id.clone());
                state.designs.rename_id = None;
                ui.memory_mut(|m| m.close_popup());
            }
        },
    );
}

fn draw_popup_action_item(
    ui: &mut egui::Ui,
    icon: IconKind,
    label: &str,
    enabled: bool,
    danger: bool,
) -> egui::Response {
    let actual_enabled = enabled && ui.is_enabled();
    let sense = if actual_enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let h = theme::control_h(ui);
    let w = ui.available_width().max(110.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), sense);
    let hovered = actual_enabled && resp.hovered();
    let pressed = actual_enabled && resp.is_pointer_button_down_on();
    let (bg, border, fg) = if !actual_enabled {
        (
            Color32::TRANSPARENT,
            Color32::TRANSPARENT,
            theme::GLASS_DISABLED,
        )
    } else if danger {
        if pressed {
            (
                theme::GLASS_DANGER_ACTIVE_BG,
                theme::GLASS_DANGER,
                theme::GLASS_DANGER_TEXT,
            )
        } else if hovered {
            (
                theme::GLASS_DANGER_BG,
                theme::GLASS_DANGER.gamma_multiply(0.75),
                theme::GLASS_DANGER,
            )
        } else {
            (
                Color32::TRANSPARENT,
                Color32::TRANSPARENT,
                theme::GLASS_TEXT_DIM,
            )
        }
    } else if pressed {
        (theme::GLASS_BTN_ACTIVE, theme::GLASS_BORDER, Color32::WHITE)
    } else if hovered {
        (
            theme::GLASS_ROW_HOVER,
            theme::GLASS_BORDER,
            theme::GLASS_TEXT,
        )
    } else {
        (
            Color32::TRANSPARENT,
            Color32::TRANSPARENT,
            theme::GLASS_TEXT,
        )
    };

    let cr = CornerRadius::same(theme::radius::CTRL);
    let painter = ui.painter();
    if bg != Color32::TRANSPARENT {
        painter.rect_filled(rect, cr, bg);
    }
    if border != Color32::TRANSPARENT {
        painter.rect_stroke(rect, cr, Stroke::new(1.0, border), StrokeKind::Inside);
    }
    let icon_side = (h * 0.62).clamp(10.0, 16.0);
    let icon_rect = Rect::from_center_size(
        Pos2::new(
            rect.left() + theme::sp::M + icon_side * 0.5,
            rect.center().y,
        ),
        Vec2::splat(icon_side),
    );
    paint_icon(painter, icon_rect, icon, fg);

    let font = ui
        .style()
        .text_styles
        .get(&egui::TextStyle::Button)
        .cloned()
        .unwrap_or_else(|| egui::FontId::proportional(super::DEFAULT_FONT_SIZE_PX));
    let galley = painter.layout_no_wrap(label.to_owned(), font, fg);
    let text_x = icon_rect.right() + theme::sp::M;
    let text_clip = Rect::from_min_max(
        Pos2::new(text_x, rect.top() + 1.0),
        Pos2::new(
            (rect.right() - theme::sp::S).max(text_x),
            rect.bottom() - 1.0,
        ),
    );
    painter.with_clip_rect(text_clip).galley(
        Pos2::new(text_x, rect.center().y - galley.size().y * 0.5),
        galley,
        fg,
    );
    resp
}
