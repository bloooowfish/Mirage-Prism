use std::collections::HashMap;

use egui::{Color32, CornerRadius, Pos2, RichText, Stroke, Vec2};

use crate::catalog::HousingCatalog;
use crate::catalog::search::fold_text;
use crate::editor::document::{ObjectGroup, PlacedObject};
use crate::editor::selection::SelectionMode;
use crate::scene::ids::{GroupId, ObjectId, ZoneScope};

use super::dye_picker::stain_color32;
use super::{
    EditorUiCommand, EditorUiContext, EditorUiState, GLASS_ACCENT, GLASS_AMBER, GLASS_BORDER,
    GLASS_CARD_BG, GLASS_CARD_SELECTED, GLASS_DANGER, GLASS_MUTED, GLASS_TEXT, OutlinerFilter,
    draw_icon_tile, matches_folded_query, resolve_object_name,
};

const ROW_HEIGHT: f32 = 28.0;

enum OutlinerRow {
    Group {
        group_idx: usize,
        member_ids: Vec<ObjectId>,
    },
    Object {
        obj_idx: usize,
        indented: bool,
    },
}

pub fn draw_outliner_drawer(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let scope = data.session.active_scope();
    let objects = data.session.document.scope_objects(scope);
    let groups = data.session.document.scope_groups(scope);
    let hidden_count = objects.iter().filter(|o| o.hidden).count();

    draw_outliner_header(
        ui,
        objects.len(),
        data.session.selection.len(),
        hidden_count,
        commands,
    );
    draw_outliner_search_and_filter(ui, state);
    ui.separator();

    let rows = build_visible_rows(state, data, objects, groups, scope);
    if rows.is_empty() {
        ui.add_space(16.0);
        ui.centered_and_justified(|ui| {
            ui.colored_label(GLASS_MUTED, "표시할 배치 가구가 없습니다.");
        });
        return;
    }

    let visible_obj_ids: Vec<ObjectId> = rows
        .iter()
        .filter_map(|r| match r {
            OutlinerRow::Object { obj_idx, .. } => Some(objects[*obj_idx].id),
            OutlinerRow::Group { .. } => None,
        })
        .collect();

    egui::ScrollArea::vertical()
        .id_salt("mp_outliner_scroll")
        .auto_shrink([false, false])
        .show_rows(ui, ROW_HEIGHT, rows.len(), |ui, range| {
            for row in &rows[range] {
                match row {
                    OutlinerRow::Group {
                        group_idx,
                        member_ids,
                    } => {
                        draw_group_row(ui, &groups[*group_idx], member_ids, data, commands);
                    }
                    OutlinerRow::Object { obj_idx, indented } => {
                        draw_object_row(
                            ui,
                            &objects[*obj_idx],
                            *indented,
                            &visible_obj_ids,
                            state,
                            data,
                            commands,
                        );
                    }
                }
            }
        });
}

fn draw_outliner_header(
    ui: &mut egui::Ui,
    total: usize,
    selected: usize,
    hidden: usize,
    commands: &mut Vec<EditorUiCommand>,
) {
    ui.horizontal(|ui| {
        ui.strong("아웃라이너");
        ui.label(
            RichText::new(format!("{total}개 (선택 {selected})"))
                .small()
                .color(GLASS_MUTED),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if selected > 0 && ui.small_button("선택해제").clicked() {
                commands.push(EditorUiCommand::ClearSelection);
            }
            if hidden > 0 && ui.small_button("모두표시").clicked() {
                commands.push(EditorUiCommand::UnhideAll);
            }
        });
    });
}

fn draw_outliner_search_and_filter(ui: &mut egui::Ui, state: &mut EditorUiState) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let w = (ui.available_width()
            - if state.outliner.search.is_empty() {
                0.0
            } else {
                24.0
            })
        .max(100.0);
        ui.add(
            egui::TextEdit::singleline(&mut state.outliner.search)
                .desired_width(w)
                .hint_text("배치 가구 · 라벨 · 그룹 검색..."),
        );
        if !state.outliner.search.is_empty() && ui.small_button("✕").clicked() {
            state.outliner.search.clear();
        }
    });
    ui.add_space(3.0);
    ui.horizontal(|ui| {
        let filters = [
            (OutlinerFilter::All, "전체"),
            (OutlinerFilter::Selected, "선택"),
            (OutlinerFilter::Hidden, "숨김"),
            (OutlinerFilter::Locked, "잠금"),
        ];
        for (flt, lbl) in filters {
            if ui
                .selectable_label(state.outliner.filter == flt, lbl)
                .clicked()
            {
                state.outliner.filter = flt;
            }
        }
    });
}

fn build_visible_rows(
    state: &EditorUiState,
    data: &EditorUiContext<'_>,
    objects: &[PlacedObject],
    groups: &[ObjectGroup],
    scope: ZoneScope,
) -> Vec<OutlinerRow> {
    let query = fold_text(&state.outliner.search);
    let mut by_group: HashMap<GroupId, Vec<usize>> = HashMap::new();
    let mut ungrouped: Vec<usize> = Vec::new();

    for (idx, obj) in objects.iter().enumerate() {
        if !passes_object_filter(obj, state.outliner.filter, &query, data, scope) {
            continue;
        }
        if let Some(gid) = obj.group_id
            && groups.iter().any(|g| g.id == gid)
        {
            by_group.entry(gid).or_default().push(idx);
        } else {
            ungrouped.push(idx);
        }
    }

    let mut rows = Vec::with_capacity(groups.len() + objects.len());
    for (g_idx, group) in groups.iter().enumerate() {
        let matched = by_group.remove(&group.id).unwrap_or_default();
        let group_matches = query.is_empty() || fold_text(&group.name).contains(&query);
        if matched.is_empty() && (!group_matches || state.outliner.filter != OutlinerFilter::All) {
            continue;
        }
        let all_members: Vec<ObjectId> = objects
            .iter()
            .filter(|o| o.group_id == Some(group.id) && !o.hidden)
            .map(|o| o.id)
            .collect();
        rows.push(OutlinerRow::Group {
            group_idx: g_idx,
            member_ids: all_members,
        });
        if !group.collapsed || !query.is_empty() {
            for obj_idx in matched {
                rows.push(OutlinerRow::Object {
                    obj_idx,
                    indented: true,
                });
            }
        }
    }

    for obj_idx in ungrouped {
        rows.push(OutlinerRow::Object {
            obj_idx,
            indented: false,
        });
    }
    rows
}

fn passes_object_filter(
    obj: &PlacedObject,
    filter: OutlinerFilter,
    query: &str,
    data: &EditorUiContext<'_>,
    scope: ZoneScope,
) -> bool {
    let state_ok = match filter {
        OutlinerFilter::All => true,
        OutlinerFilter::Selected => data.session.selection.contains(obj.id),
        OutlinerFilter::Hidden => obj.hidden,
        OutlinerFilter::Locked => obj.locked,
    };
    if !state_ok {
        return false;
    }
    if query.is_empty() {
        return true;
    }
    let label_folded = fold_text(&obj.label);
    if !label_folded.is_empty() && label_folded.contains(query) {
        return true;
    }
    let id_text = obj.catalog_id.to_string();
    if let Some(entry) = data
        .catalog
        .and_then(|c| c.furniture_by_catalog(scope, obj.catalog_id))
    {
        return matches_folded_query(
            &entry.name_folded,
            &entry.alias_folded,
            &entry.chosung,
            &id_text,
            query,
        );
    }
    id_text.contains(query)
}

fn draw_group_row(
    ui: &mut egui::Ui,
    group: &ObjectGroup,
    member_ids: &[ObjectId],
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let any_selected = member_ids
        .iter()
        .any(|id| data.session.selection.contains(*id));
    let bg = if any_selected {
        GLASS_CARD_SELECTED
    } else {
        GLASS_CARD_BG
    };

    egui::Frame::new()
        .fill(bg)
        .corner_radius(CornerRadius::same(4))
        .inner_margin(egui::Margin::symmetric(4, 2))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let arrow = if group.collapsed { "▸" } else { "▾" };
                if ui.small_button(arrow).clicked() {
                    commands.push(EditorUiCommand::ToggleGroupCollapsed {
                        id: group.id,
                        collapsed: !group.collapsed,
                    });
                }
                if let Some([r, g, b]) = group.color_rgb {
                    let (dot_rect, _) =
                        ui.allocate_exact_size(Vec2::splat(8.0), egui::Sense::hover());
                    ui.painter()
                        .circle_filled(dot_rect.center(), 4.0, Color32::from_rgb(r, g, b));
                }
                let title = format!("{} ({})", group.name, member_ids.len());
                if ui
                    .add(egui::Button::new(RichText::new(title).strong()).frame(false))
                    .clicked()
                    && !member_ids.is_empty()
                {
                    commands.push(EditorUiCommand::SelectObjects {
                        ids: member_ids.to_vec(),
                        mode: SelectionMode::Replace,
                        drill_down: true,
                    });
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    if ui.small_button("⊟").on_hover_text("그룹 해제").clicked() {
                        commands.push(EditorUiCommand::UngroupGroup(group.id));
                    }
                    let lock_col = if group.locked {
                        GLASS_AMBER
                    } else {
                        GLASS_MUTED
                    };
                    if ui
                        .small_button(
                            RichText::new(if group.locked { "🔒" } else { "🔓" }).color(lock_col),
                        )
                        .on_hover_text("그룹 잠금 전환")
                        .clicked()
                    {
                        commands.push(EditorUiCommand::ToggleGroupLocked {
                            id: group.id,
                            locked: !group.locked,
                        });
                    }
                    let eye_col = if group.hidden {
                        GLASS_MUTED
                    } else {
                        GLASS_TEXT
                    };
                    if ui
                        .small_button(RichText::new("👁").color(eye_col))
                        .on_hover_text("그룹 숨김 전환")
                        .clicked()
                    {
                        commands.push(EditorUiCommand::ToggleGroupHidden {
                            id: group.id,
                            hidden: !group.hidden,
                        });
                    }
                });
            });
        });
}

fn draw_object_row(
    ui: &mut egui::Ui,
    obj: &PlacedObject,
    indented: bool,
    visible_obj_ids: &[ObjectId],
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let selected = data.session.selection.contains(obj.id);
    let scope = data.session.active_scope();
    let icon_id = data
        .catalog
        .and_then(|c| c.furniture_by_catalog(scope, obj.catalog_id))
        .map(|e| e.icon_id)
        .unwrap_or(0);
    let name = resolve_object_name(obj, scope, data.catalog);

    let bg = if selected {
        GLASS_CARD_SELECTED
    } else {
        Color32::TRANSPARENT
    };

    egui::Frame::new()
        .fill(bg)
        .corner_radius(CornerRadius::same(4))
        .inner_margin(egui::Margin::symmetric(4, 2))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                if indented {
                    ui.add_space(14.0);
                }
                draw_icon_tile(
                    ui,
                    data.icon_atlas,
                    data.icon_atlas_texture_id,
                    data.frame_index,
                    icon_id,
                    Vec2::splat(20.0),
                );
                draw_stain_dot(ui, obj.stain, data.catalog);

                let text_w = (ui.available_width() - 78.0).max(60.0);
                let (rect, resp) =
                    ui.allocate_exact_size(Vec2::new(text_w, 20.0), egui::Sense::click());
                let text_col = if obj.hidden {
                    GLASS_MUTED.gamma_multiply(0.7)
                } else if selected {
                    GLASS_ACCENT
                } else {
                    GLASS_TEXT
                };
                ui.painter().with_clip_rect(rect).text(
                    Pos2::new(rect.left(), rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    &name,
                    egui::FontId::proportional(12.0),
                    text_col,
                );

                handle_row_selection_clicks(&resp, ui, obj.id, visible_obj_ids, state, commands);
                draw_object_row_buttons(ui, obj, commands);
            });
        });
}

fn draw_stain_dot(ui: &mut egui::Ui, stain: u8, catalog: Option<&HousingCatalog>) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(8.0), egui::Sense::hover());
    if stain != 0 {
        let col = stain_color32(stain, catalog);
        ui.painter().circle_filled(rect.center(), 4.0, col);
        ui.painter()
            .circle_stroke(rect.center(), 4.0, Stroke::new(0.8, GLASS_BORDER));
    }
}

fn handle_row_selection_clicks(
    resp: &egui::Response,
    ui: &egui::Ui,
    id: ObjectId,
    visible_obj_ids: &[ObjectId],
    state: &mut EditorUiState,
    commands: &mut Vec<EditorUiCommand>,
) {
    if resp.double_clicked() {
        commands.push(EditorUiCommand::FocusObject(id));
        return;
    }
    if !resp.clicked() {
        return;
    }
    let mods = ui.input(|i| i.modifiers);
    if mods.shift
        && let Some(anchor) = state.outliner.last_clicked_id
        && let Some(range_ids) = collect_range_ids(visible_obj_ids, anchor, id)
    {
        commands.push(EditorUiCommand::SelectObjects {
            ids: range_ids,
            mode: SelectionMode::Add,
            drill_down: true,
        });
        state.outliner.last_clicked_id = Some(id);
        return;
    }
    let mode = if mods.ctrl || mods.command {
        SelectionMode::Toggle
    } else {
        SelectionMode::Replace
    };
    commands.push(EditorUiCommand::SelectObjects {
        ids: vec![id],
        mode,
        drill_down: true,
    });
    state.outliner.last_clicked_id = Some(id);
}

fn collect_range_ids(
    visible: &[ObjectId],
    anchor: ObjectId,
    target: ObjectId,
) -> Option<Vec<ObjectId>> {
    let a = visible.iter().position(|&x| x == anchor)?;
    let b = visible.iter().position(|&x| x == target)?;
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    Some(visible[lo..=hi].to_vec())
}

fn draw_object_row_buttons(
    ui: &mut egui::Ui,
    obj: &PlacedObject,
    commands: &mut Vec<EditorUiCommand>,
) {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        if ui
            .add_enabled(
                !obj.locked,
                egui::Button::new(RichText::new("✕").small().color(GLASS_DANGER)).frame(false),
            )
            .on_hover_text("가구 삭제")
            .clicked()
        {
            commands.push(EditorUiCommand::DeleteObjects(vec![obj.id]));
        }
        let lock_col = if obj.locked { GLASS_AMBER } else { GLASS_MUTED };
        if ui
            .add(
                egui::Button::new(
                    RichText::new(if obj.locked { "🔒" } else { "🔓" })
                        .small()
                        .color(lock_col),
                )
                .frame(false),
            )
            .on_hover_text(if obj.locked {
                "잠금 해제"
            } else {
                "잠금"
            })
            .clicked()
        {
            commands.push(EditorUiCommand::ToggleObjectLocked {
                id: obj.id,
                locked: !obj.locked,
            });
        }
        let eye_col = if obj.hidden {
            GLASS_MUTED.gamma_multiply(0.55)
        } else {
            GLASS_TEXT
        };
        if ui
            .add(egui::Button::new(RichText::new("👁").small().color(eye_col)).frame(false))
            .on_hover_text(if obj.hidden { "표시" } else { "숨기기" })
            .clicked()
        {
            commands.push(EditorUiCommand::ToggleObjectHidden {
                id: obj.id,
                hidden: !obj.hidden,
            });
        }
    });
}
