use egui::{PopupCloseBehavior, RichText, Vec2};

use crate::catalog::HousingCatalog;
use crate::catalog::search::fold_text;
use crate::catalog::types::{
    AquariumFishCatalogEntry, FurnitureEntry, MaterialChoiceEntry, SpecialBehavior,
};
use crate::editor::document::{PlacedObject, Transform3D, normalize_yaw};
use crate::editor::transforms::{AlignMode, Axis, CoordSpace, RotationPivot};
use crate::scene::ids::{ObjectId, ZoneScope};

use super::dye_picker::{DyePickerEnv, DyeSearchSlot, draw_stain_swatch_popover};
use super::icons::{
    IconKind, dropdown_box_button, frameless_icon_button, icon_text_button,
    paint_inline_icon_label, selectable_icon_button,
};
use super::{
    ActiveMultiDrag, ActiveSingleDrag, EditorUiCommand, EditorUiContext, EditorUiState,
    GLASS_ACCENT, GLASS_AMBER, GLASS_DANGER, GLASS_MUTED, GLASS_TEXT, card_frame, draw_icon_tile,
    matches_folded_query,
};

pub fn draw_inspector_panel(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    ui.horizontal(|ui| {
        ui.strong("인스펙터");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let exp_side = (state.font_size_px + 8.0).round().clamp(20.0, 28.0);
            let (exp_icon, exp_tip) = if state.inspector_expanded {
                (IconKind::ChevronDown, "배치 목록과 함께 분할 보기")
            } else {
                (IconKind::ChevronUp, "인스펙터 전체 높이로 펼치기")
            };
            if selectable_icon_button(
                ui,
                state.inspector_expanded,
                exp_icon,
                Vec2::splat(exp_side),
                GLASS_MUTED,
                exp_tip,
            )
            .clicked()
            {
                state.inspector_expanded = !state.inspector_expanded;
            }
            let (pin_icon, pin_txt, pin_col) = if state.inspector_pinned {
                (IconKind::PinActive, "고정됨", GLASS_ACCENT)
            } else {
                (IconKind::Pin, "고정", GLASS_MUTED)
            };
            if icon_text_button(
                ui,
                state.inspector_pinned,
                pin_icon,
                pin_txt,
                pin_col,
                "선택 해제 시에도 인스펙터 패널 유지",
            )
            .clicked()
            {
                state.inspector_pinned = !state.inspector_pinned;
            }
        });
    });
    ui.separator();

    let esc_pressed = ui.input(|i| i.key_pressed(egui::Key::Escape));
    if esc_pressed
        && (state.inspector.active_single_drag.take().is_some()
            || state.inspector.active_multi_drag.take().is_some())
    {
        commands.push(EditorUiCommand::CancelTransformGesture);
    }

    let sel_len = data.session.selection.len();
    if sel_len == 0 {
        state.inspector.active_single_drag = None;
        state.inspector.active_multi_drag = None;
        ui.add_space(16.0);
        ui.colored_label(GLASS_MUTED, "선택된 가구가 없습니다.");
        ui.small("뷰포트에서 가구를 클릭하거나 아웃라이너에서 선택하세요.");
        return;
    }

    egui::ScrollArea::vertical()
        .id_salt("mp_inspector_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if sel_len == 1 {
                state.inspector.active_multi_drag = None;
                let id = data.session.selection.ordered_ids()[0];
                let scope = data.session.active_scope();
                let obj = data
                    .session
                    .document
                    .scope_objects(scope)
                    .iter()
                    .find(|o| o.id == id)
                    .cloned();
                if let Some(obj) = obj {
                    draw_single_inspector(ui, &obj, scope, state, data, commands);
                }
            } else {
                state.inspector.active_single_drag = None;
                draw_multi_inspector(ui, state, data, commands);
            }
        });
}

fn draw_single_inspector(
    ui: &mut egui::Ui,
    obj: &PlacedObject,
    scope: ZoneScope,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let entry = data
        .catalog
        .and_then(|c| c.furniture_by_catalog(scope, obj.catalog_id))
        .cloned();
    let is_locked = is_object_effectively_locked(obj, data, scope);

    draw_single_identity_card(ui, obj, entry.as_ref(), state, data, commands);
    ui.add_space(6.0);
    draw_single_quick_actions(ui, obj, is_locked, commands);
    ui.add_space(6.0);
    draw_single_transform_card(ui, obj, is_locked, state, data, commands);
    ui.add_space(6.0);
    draw_single_stain_card(ui, obj, entry.as_ref(), is_locked, state, data, commands);
    ui.add_space(6.0);
    draw_single_special_card(ui, obj, entry.as_ref(), is_locked, state, data, commands);
}

fn is_object_effectively_locked(
    obj: &PlacedObject,
    data: &EditorUiContext<'_>,
    scope: ZoneScope,
) -> bool {
    if obj.locked {
        return true;
    }
    let Some(gid) = obj.group_id else {
        return false;
    };
    data.session
        .document
        .scope_groups(scope)
        .iter()
        .any(|g| g.id == gid && g.locked)
}

fn draw_single_identity_card(
    ui: &mut egui::Ui,
    obj: &PlacedObject,
    entry: Option<&FurnitureEntry>,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    if state.inspector.label_edit_id != Some(obj.id) {
        state.inspector.label_edit_id = Some(obj.id);
        state.inspector.label_buffer = obj.label.clone();
    }
    card_frame(false).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let icon_id = entry.map(|e| e.icon_id).unwrap_or(0);
            let icon_side = (state.font_size_px * 2.85).round().clamp(36.0, 52.0);
            draw_icon_tile(
                ui,
                data.icon_atlas,
                data.icon_atlas_texture_id,
                data.frame_index,
                icon_id,
                Vec2::splat(icon_side),
            );
            ui.vertical(|ui| {
                let title = entry.map(|e| e.name.as_str()).unwrap_or("알 수 없는 가구");
                ui.label(RichText::new(title).strong());
                let sub = match entry.filter(|e| !e.alias_name.is_empty()) {
                    Some(e) => format!("{} · #{}", e.alias_name, obj.catalog_id),
                    None => format!("가구 #{} · 아이템 #{}", obj.catalog_id, obj.item_id),
                };
                ui.label(RichText::new(sub).small().color(GLASS_MUTED));
            });
        });

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.small("라벨:");
            let resp = ui.add(
                egui::TextEdit::singleline(&mut state.inspector.label_buffer)
                    .desired_width((ui.available_width() - 4.0).max(100.0))
                    .hint_text("사용자 지정 라벨..."),
            );
            let committed = (resp.lost_focus() && state.inspector.label_buffer != obj.label)
                || (resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
            if committed && state.inspector.label_buffer != obj.label {
                commands.push(EditorUiCommand::SetObjectLabel {
                    id: obj.id,
                    label: state.inspector.label_buffer.clone(),
                });
            }
        });
    });
}

fn draw_single_quick_actions(
    ui: &mut egui::Ui,
    obj: &PlacedObject,
    is_locked: bool,
    commands: &mut Vec<EditorUiCommand>,
) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        if ui
            .small_button("F 포커스")
            .on_hover_text("선택 가구로 카메라 이동 (F)")
            .clicked()
        {
            commands.push(EditorUiCommand::FocusObject(obj.id));
        }
        if icon_text_button(
            ui,
            obj.locked,
            if obj.locked {
                IconKind::Lock
            } else {
                IconKind::Unlock
            },
            if obj.locked { "잠김" } else { "잠금" },
            if obj.locked { GLASS_AMBER } else { GLASS_MUTED },
            if obj.locked {
                "잠금 해제"
            } else {
                "잠금"
            },
        )
        .clicked()
        {
            commands.push(EditorUiCommand::ToggleObjectLocked {
                id: obj.id,
                locked: !obj.locked,
            });
        }
        if icon_text_button(
            ui,
            obj.hidden,
            if obj.hidden {
                IconKind::EyeOff
            } else {
                IconKind::Eye
            },
            if obj.hidden { "숨김됨" } else { "숨김" },
            if obj.hidden { GLASS_MUTED } else { GLASS_TEXT },
            if obj.hidden { "표시" } else { "숨기기" },
        )
        .clicked()
        {
            commands.push(EditorUiCommand::ToggleObjectHidden {
                id: obj.id,
                hidden: !obj.hidden,
            });
        }
        if ui.small_button("복제").clicked() {
            commands.push(EditorUiCommand::DuplicateSelected);
        }
        if ui
            .add_enabled(
                !is_locked,
                egui::Button::new(RichText::new("삭제").color(GLASS_DANGER)).small(),
            )
            .clicked()
        {
            commands.push(EditorUiCommand::DeleteObjects(vec![obj.id]));
        }
    });
}

fn draw_single_transform_card(
    ui: &mut egui::Ui,
    obj: &PlacedObject,
    is_locked: bool,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    card_frame(false).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new("위치 · 회전").strong());
            if is_locked {
                paint_inline_icon_label(ui, IconKind::Lock, "잠금됨", GLASS_AMBER);
            }
        });
        ui.add_space(4.0);

        let mut tf = state
            .inspector
            .active_single_drag
            .as_ref()
            .filter(|d| d.object_id == obj.id)
            .map(|d| d.working)
            .unwrap_or(obj.transform);

        ui.add_enabled_ui(!is_locked, |ui| {
            let mut yaw_deg = tf.rotation_rad.to_degrees();
            let mut any_started = false;
            let mut any_stopped = false;
            let mut any_changed = false;

            egui::Grid::new("mp_single_tf_grid")
                .num_columns(2)
                .spacing([8.0, 4.0])
                .show(ui, |ui| {
                    let axes = [("X", 0usize), ("Y", 1), ("Z", 2)];
                    for (lbl, idx) in axes {
                        ui.label(lbl);
                        let resp = ui.add(
                            egui::DragValue::new(&mut tf.pos[idx])
                                .speed(0.02)
                                .fixed_decimals(3),
                        );
                        any_started |= resp.drag_started();
                        any_stopped |= resp.drag_stopped();
                        any_changed |= resp.changed();
                        ui.end_row();
                    }

                    ui.label("회전");
                    let resp = ui.add(
                        egui::DragValue::new(&mut yaw_deg)
                            .speed(0.5)
                            .fixed_decimals(1)
                            .suffix("°"),
                    );
                    any_started |= resp.drag_started();
                    any_stopped |= resp.drag_stopped();
                    any_changed |= resp.changed();
                    ui.end_row();
                });

            if any_changed {
                tf.rotation_rad = normalize_yaw(yaw_deg.to_radians());
            }

            emit_single_transform_gesture(
                obj.id,
                tf,
                any_started,
                any_changed,
                any_stopped,
                state,
                commands,
            );

            ui.add_space(6.0);
            draw_nudge_controls(ui, data, commands);
        });
    });
}

fn emit_single_transform_gesture(
    id: ObjectId,
    next_tf: Transform3D,
    started: bool,
    changed: bool,
    stopped: bool,
    state: &mut EditorUiState,
    commands: &mut Vec<EditorUiCommand>,
) {
    if started {
        state.inspector.active_single_drag = Some(ActiveSingleDrag {
            object_id: id,
            working: next_tf,
        });
        commands.push(EditorUiCommand::BeginTransformGesture {
            label: "Transform furniture".to_owned(),
        });
    }
    if changed {
        if let Some(drag) = state
            .inspector
            .active_single_drag
            .as_mut()
            .filter(|d| d.object_id == id)
        {
            drag.working = next_tf;
            commands.push(EditorUiCommand::PreviewTransformGesture {
                entries: vec![(id, next_tf)],
            });
        } else {
            commands.push(EditorUiCommand::SetObjectTransform {
                id,
                transform: next_tf,
            });
        }
    }
    if stopped && state.inspector.active_single_drag.take().is_some() {
        commands.push(EditorUiCommand::CommitTransformGesture);
    }
}

fn draw_nudge_controls(
    ui: &mut egui::Ui,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let step = data.snap.grid_step.unwrap_or(0.1);
    let ang = data.snap.angle_step_deg.unwrap_or(15.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(3.0, 3.0);
        let nudges = [
            ("-X", [-step, 0.0, 0.0]),
            ("+X", [step, 0.0, 0.0]),
            ("-Y", [0.0, -step, 0.0]),
            ("+Y", [0.0, step, 0.0]),
            ("-Z", [0.0, 0.0, -step]),
            ("+Z", [0.0, 0.0, step]),
        ];
        for (lbl, delta) in nudges {
            if ui
                .small_button(lbl)
                .on_hover_text(format!("{step} 스냅 이동"))
                .clicked()
            {
                commands.push(EditorUiCommand::TranslateSelected {
                    delta,
                    space: data.coord_space,
                    merge: true,
                });
            }
        }
        if ui.small_button(format!("-{ang}°")).clicked() {
            commands.push(EditorUiCommand::RotateSelected {
                delta_rad: (-ang).to_radians(),
                pivot: RotationPivot::IndividualOrigins,
            });
        }
        if ui.small_button(format!("+{ang}°")).clicked() {
            commands.push(EditorUiCommand::RotateSelected {
                delta_rad: ang.to_radians(),
                pivot: RotationPivot::IndividualOrigins,
            });
        }
        if ui
            .small_button("바닥으로")
            .on_hover_text("선택 가구를 바닥 높이로 내림")
            .clicked()
        {
            commands.push(EditorUiCommand::DropSelectedToFloor);
        }
    });
}

fn draw_single_stain_card(
    ui: &mut egui::Ui,
    obj: &PlacedObject,
    entry: Option<&FurnitureEntry>,
    is_locked: bool,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    card_frame(false).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new("염색").strong());
        let dyeable = entry.is_none_or(|e| e.dye_count > 0) || obj.stain != 0;
        if !dyeable {
            ui.colored_label(GLASS_MUTED, "염색을 지원하지 않는 가구입니다.");
            return;
        }
        ui.add_enabled_ui(!is_locked, |ui| {
            let dye_env = DyePickerEnv {
                catalog: data.catalog,
                presets_root: data.repo.root(),
            };
            if let Some(stain) = draw_stain_swatch_popover(
                ui,
                "mp_insp_single_dye",
                obj.stain,
                DyeSearchSlot::Inspector,
                state,
                &dye_env,
            ) && stain != obj.stain
            {
                commands.push(EditorUiCommand::DyeSelected { stain });
            }
        });
    });
}

fn draw_single_special_card(
    ui: &mut egui::Ui,
    obj: &PlacedObject,
    entry: Option<&FurnitureEntry>,
    is_locked: bool,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let special = entry.map(|e| e.special).unwrap_or(SpecialBehavior::None);
    let has_specific = matches!(
        special,
        SpecialBehavior::Aquarium { .. }
            | SpecialBehavior::MaterialSlot { .. }
            | SpecialBehavior::InteractiveSwitch
    );

    if has_specific {
        card_frame(false).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add_enabled_ui(!is_locked, |ui| match special {
                SpecialBehavior::Aquarium { tier } => {
                    draw_aquarium_editor(ui, obj, tier, state, data, commands);
                }
                SpecialBehavior::MaterialSlot { vase_kind } => {
                    draw_material_slot_editor(ui, obj, vase_kind, state, data, commands);
                }
                SpecialBehavior::InteractiveSwitch => {
                    draw_interactive_switch_editor(ui, obj, commands);
                }
                _ => {}
            });
        });
        ui.add_space(4.0);
    }

    egui::CollapsingHeader::new(RichText::new("고급 상태 값").small().color(GLASS_MUTED))
        .id_salt("mp_insp_adv_sgb")
        .default_open(false)
        .show(ui, |ui| {
            ui.add_enabled_ui(!is_locked, |ui| {
                let mut sgb_state = obj.sgb_state;
                ui.horizontal(|ui| {
                    ui.small("상태 번호:");
                    if ui
                        .add(egui::DragValue::new(&mut sgb_state).range(0..=15))
                        .changed()
                    {
                        commands.push(EditorUiCommand::SetObjectCustomData {
                            id: obj.id,
                            material_item_key: obj.material_item_key,
                            sgb_state,
                            object_data: Box::new(obj.object_data.clone()),
                        });
                    }
                });
            });
        });
}

fn draw_interactive_switch_editor(
    ui: &mut egui::Ui,
    obj: &PlacedObject,
    commands: &mut Vec<EditorUiCommand>,
) {
    ui.label(RichText::new("상호작용 스위치").strong());
    ui.add_space(4.0);
    let is_alt = obj.sgb_state > 0;
    let label = if is_alt {
        "상태: 전환됨 (State 1) — 클릭하여 복원"
    } else {
        "상태: 기본 (State 0) — 클릭하여 전환"
    };
    if ui.selectable_label(is_alt, label).clicked() {
        let next_state = if is_alt { 0 } else { 1 };
        commands.push(EditorUiCommand::SetObjectCustomData {
            id: obj.id,
            material_item_key: obj.material_item_key,
            sgb_state: next_state,
            object_data: Box::new(obj.object_data.clone()),
        });
    }
}

fn draw_material_slot_editor(
    ui: &mut egui::Ui,
    obj: &PlacedObject,
    vase_kind: u8,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let title = match vase_kind {
        1 => "화병 꽃 선택",
        2 => "액자 그림 선택",
        3 => "칸막이 벽지 선택",
        4..=7 => "어탁 캔버스 선택",
        _ => "커스텀 재질 선택",
    };
    ui.label(RichText::new(title).strong());
    ui.add_space(4.0);

    let choices: Vec<MaterialChoiceEntry> = data
        .catalog
        .map(|c| c.material_choices_for_vase(vase_kind).to_vec())
        .unwrap_or_default();

    let current_name = if obj.material_item_key == 0 {
        "비어 있음 (0)".to_owned()
    } else {
        choices
            .iter()
            .find(|m| m.vase_flower_row_id == obj.material_item_key)
            .map(|m| m.name.clone())
            .unwrap_or_else(|| format!("Material #{}", obj.material_item_key))
    };

    let btn_h = (state.font_size_px + 10.0).round().max(24.0);
    let row_h = (state.font_size_px + 12.0).round().max(26.0);
    let icon_side = (row_h - 6.0).clamp(18.0, 26.0);

    let popup_id = ui.make_persistent_id("mp_insp_material_popup");
    let resp = dropdown_box_button(
        ui,
        &current_name,
        Vec2::new(ui.available_width(), btn_h),
        "커스텀 재질 선택",
    );
    if resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(popup_id));
    }

    let mut next_key = None;
    egui::popup_below_widget(
        ui,
        popup_id,
        &resp,
        PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            ui.set_min_width(240.0);
            ui.add(
                egui::TextEdit::singleline(&mut state.inspector.material_search)
                    .desired_width(230.0)
                    .hint_text("이름 · 초성 검색..."),
            );
            ui.add_space(4.0);
            if ui
                .selectable_label(obj.material_item_key == 0, "비어 있음 (0)")
                .clicked()
            {
                next_key = Some(0);
                ui.memory_mut(|m| m.close_popup());
                return;
            }
            let q = fold_text(&state.inspector.material_search);
            let filtered: Vec<&MaterialChoiceEntry> = choices
                .iter()
                .filter(|m| {
                    let id_str = m.vase_flower_row_id.to_string();
                    matches_folded_query(&m.name_folded, &m.alias_folded, &m.chosung, &id_str, &q)
                })
                .collect();

            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                egui::ScrollArea::vertical()
                    .id_salt("mp_insp_material_scroll")
                    .max_height(240.0)
                    .auto_shrink([false, false])
                    .show_rows(ui, row_h, filtered.len(), |ui, range| {
                        for choice in &filtered[range] {
                            ui.allocate_ui_with_layout(
                                Vec2::new(ui.available_width(), row_h),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.spacing_mut().interact_size.y = (row_h - 4.0).max(18.0);
                                    draw_icon_tile(
                                        ui,
                                        data.icon_atlas,
                                        data.icon_atlas_texture_id,
                                        data.frame_index,
                                        choice.icon_id,
                                        Vec2::splat(icon_side),
                                    );
                                    if ui
                                        .selectable_label(
                                            obj.material_item_key == choice.vase_flower_row_id,
                                            &choice.name,
                                        )
                                        .clicked()
                                    {
                                        next_key = Some(choice.vase_flower_row_id);
                                        ui.memory_mut(|m| m.close_popup());
                                    }
                                },
                            );
                        }
                    });
            });
        },
    );

    if let Some(key) = next_key
        && key != obj.material_item_key
    {
        commands.push(EditorUiCommand::SetObjectCustomData {
            id: obj.id,
            material_item_key: key,
            sgb_state: obj.sgb_state,
            object_data: Box::new(obj.object_data.clone()),
        });
    }
}

fn draw_aquarium_editor(
    ui: &mut egui::Ui,
    obj: &PlacedObject,
    tier: u8,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    ui.label(RichText::new(format!("수족관 설정 (G{tier})")).strong());
    ui.add_space(4.0);

    let mut aq = obj.object_data.aquarium.clone().unwrap_or_default();
    let mut changed = false;

    if let Some(cat) = data.catalog {
        changed |= draw_aquarium_trim_combo(ui, &mut aq.trim_item_id, cat);
        changed |= draw_aquarium_water_combo(ui, &mut aq.water_param, cat);
        ui.add_space(4.0);
        for slot in 0..4usize {
            changed |= draw_aquarium_fish_slot(
                ui,
                slot,
                tier,
                aq.water_param as u8,
                &mut aq.fish_item_ids[slot],
                &mut state.inspector.fish_search,
                data,
            );
        }
    } else {
        ui.colored_label(GLASS_MUTED, "카탈로그 로딩 중...");
    }

    if changed {
        let mut next_data = obj.object_data.clone();
        let is_empty = aq.trim_item_id == 0
            && aq.water_param == 0
            && aq.fish_item_ids.iter().all(|&id| id == 0);
        next_data.aquarium = (!is_empty).then_some(aq);
        commands.push(EditorUiCommand::SetObjectCustomData {
            id: obj.id,
            material_item_key: obj.material_item_key,
            sgb_state: obj.sgb_state,
            object_data: Box::new(next_data),
        });
    }
}

fn draw_aquarium_trim_combo(
    ui: &mut egui::Ui,
    trim_item_id: &mut u32,
    catalog: &HousingCatalog,
) -> bool {
    let selected_name = if *trim_item_id == 0 {
        "기본 배경 (없음)".to_owned()
    } else {
        catalog
            .aquarium_trims
            .iter()
            .find(|t| t.item_id == *trim_item_id || u32::from(t.trim_id) == *trim_item_id)
            .map(|t| t.name.clone())
            .unwrap_or_else(|| format!("Trim #{}", *trim_item_id))
    };
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label("배경:");
        let combo_w = (ui.available_width() - 8.0).clamp(110.0, 240.0);
        egui::ComboBox::from_id_salt("mp_aq_trim")
            .width(combo_w)
            .selected_text(selected_name)
            .show_ui(ui, |ui| {
                if ui
                    .selectable_value(trim_item_id, 0, "기본 배경 (없음)")
                    .changed()
                {
                    changed = true;
                }
                for trim in &catalog.aquarium_trims {
                    if ui
                        .selectable_value(trim_item_id, trim.item_id, &trim.name)
                        .changed()
                    {
                        changed = true;
                    }
                }
            });
    });
    changed
}

fn draw_aquarium_water_combo(
    ui: &mut egui::Ui,
    water_param: &mut u16,
    catalog: &HousingCatalog,
) -> bool {
    let selected_name = if *water_param == 0 {
        "자동 (물고기 기준)".to_owned()
    } else {
        catalog
            .aquarium_waters
            .iter()
            .find(|(id, _)| u16::from(*id) == *water_param)
            .map(|(_, name)| name.clone())
            .unwrap_or_else(|| format!("Water #{}", *water_param))
    };
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label("수질:");
        let combo_w = (ui.available_width() - 8.0).clamp(110.0, 240.0);
        egui::ComboBox::from_id_salt("mp_aq_water")
            .width(combo_w)
            .selected_text(selected_name)
            .show_ui(ui, |ui| {
                if ui
                    .selectable_value(water_param, 0, "자동 (물고기 기준)")
                    .changed()
                {
                    changed = true;
                }
                for (id, name) in &catalog.aquarium_waters {
                    if ui
                        .selectable_value(water_param, u16::from(*id), name)
                        .changed()
                    {
                        changed = true;
                    }
                }
            });
    });
    changed
}

fn draw_aquarium_fish_slot(
    ui: &mut egui::Ui,
    slot: usize,
    tier: u8,
    water_kind: u8,
    fish_item_id: &mut u32,
    search: &mut String,
    data: &mut EditorUiContext<'_>,
) -> bool {
    let current_name = if *fish_item_id == 0 {
        format!("슬롯 {}: 비어 있음", slot + 1)
    } else {
        data.catalog
            .and_then(|c| {
                c.aquarium_fish
                    .iter()
                    .find(|f| f.item_id == *fish_item_id || f.fish_id == *fish_item_id)
            })
            .map(|f| format!("슬롯 {}: {}", slot + 1, f.name))
            .unwrap_or_else(|| format!("슬롯 {}: Fish #{}", slot + 1, *fish_item_id))
    };

    let font_sz = ui
        .style()
        .text_styles
        .get(&egui::TextStyle::Body)
        .map(|f| f.size)
        .unwrap_or(14.0);
    let btn_h = (font_sz + 8.0).round().max(22.0);
    let row_h = (font_sz + 12.0).round().max(26.0);
    let icon_side = (row_h - 6.0).clamp(18.0, 26.0);

    let popup_id = ui.make_persistent_id(("mp_aq_fish", slot));
    let mut changed = false;
    let btn_resp = ui
        .horizontal(|ui| {
            let clear_reserve = if *fish_item_id != 0 { btn_h + 6.0 } else { 0.0 };
            let btn_w = (ui.available_width() - clear_reserve).max(110.0);
            let resp =
                dropdown_box_button(ui, &current_name, Vec2::new(btn_w, btn_h), "물고기 선택");
            if *fish_item_id != 0
                && frameless_icon_button(
                    ui,
                    IconKind::Close,
                    Vec2::splat(btn_h),
                    GLASS_MUTED,
                    true,
                    "슬롯 비우기",
                )
                .clicked()
            {
                *fish_item_id = 0;
                changed = true;
            }
            resp
        })
        .inner;

    if btn_resp.clicked() {
        search.clear();
        ui.memory_mut(|m| m.toggle_popup(popup_id));
    }

    egui::popup_below_widget(
        ui,
        popup_id,
        &btn_resp,
        PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            ui.set_min_width(236.0);
            ui.add(
                egui::TextEdit::singleline(search)
                    .desired_width(226.0)
                    .hint_text("물고기 검색..."),
            );
            ui.add_space(4.0);
            let Some(cat) = data.catalog else {
                return;
            };
            let q = fold_text(search);
            let list: Vec<&AquariumFishCatalogEntry> = cat
                .aquarium_fish
                .iter()
                .filter(|f| f.size <= tier.max(1))
                .filter(|f| water_kind == 0 || f.water_kind == water_kind)
                .filter(|f| {
                    let id_str = f.item_id.to_string();
                    matches_folded_query(&f.name_folded, &f.alias_folded, &f.chosung, &id_str, &q)
                })
                .collect();

            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                egui::ScrollArea::vertical()
                    .id_salt(("mp_aq_fish_scroll", slot))
                    .max_height(220.0)
                    .auto_shrink([false, false])
                    .show_rows(ui, row_h, list.len(), |ui, range| {
                        for fish in &list[range] {
                            ui.allocate_ui_with_layout(
                                Vec2::new(ui.available_width(), row_h),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.spacing_mut().interact_size.y = (row_h - 4.0).max(18.0);
                                    draw_icon_tile(
                                        ui,
                                        data.icon_atlas,
                                        data.icon_atlas_texture_id,
                                        data.frame_index,
                                        fish.icon_id,
                                        Vec2::splat(icon_side),
                                    );
                                    if ui
                                        .selectable_label(
                                            *fish_item_id == fish.item_id,
                                            format!("{} (S{})", fish.name, fish.size),
                                        )
                                        .clicked()
                                    {
                                        *fish_item_id = fish.item_id;
                                        changed = true;
                                        ui.memory_mut(|m| m.close_popup());
                                    }
                                },
                            );
                        }
                    });
            });
        },
    );
    changed
}

fn draw_multi_inspector(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let scope = data.session.active_scope();
    let count = data.session.selection.len();
    let (editable_ids, locked_count) = data
        .session
        .selection
        .partition_editable(&data.session.document, scope);

    card_frame(false).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(
            RichText::new(format!("{count}개 가구 선택됨"))
                .strong()
                .color(GLASS_ACCENT),
        );
        if locked_count > 0 {
            ui.colored_label(
                GLASS_AMBER,
                format!("잠금된 {locked_count}개 항목은 변형에서 제외됩니다."),
            );
        }
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            if ui.small_button("그룹화 (Ctrl+G)").clicked() {
                commands.push(EditorUiCommand::GroupSelected {
                    name: format!("그룹 ({count})"),
                });
            }
            if ui.small_button("그룹 해제").clicked() {
                commands.push(EditorUiCommand::UngroupSelected);
            }
            if ui.small_button("F 포커스").clicked() {
                commands.push(EditorUiCommand::FocusSelected);
            }
            if ui.small_button("복제").clicked() {
                commands.push(EditorUiCommand::DuplicateSelected);
            }
            if ui
                .add_enabled(
                    !editable_ids.is_empty(),
                    egui::Button::new(RichText::new("삭제").color(GLASS_DANGER)).small(),
                )
                .clicked()
            {
                commands.push(EditorUiCommand::DeleteSelected);
            }
        });
    });

    ui.add_space(6.0);
    draw_multi_relative_transform_card(ui, &editable_ids, scope, state, data, commands);
    ui.add_space(6.0);
    draw_multi_align_distribute_mirror_card(ui, editable_ids.len(), state, commands);
    ui.add_space(6.0);
    draw_multi_batch_dye_card(ui, !editable_ids.is_empty(), state, data, commands);
}

fn draw_multi_relative_transform_card(
    ui: &mut egui::Ui,
    editable_ids: &[ObjectId],
    scope: ZoneScope,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    card_frame(false).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new("상대 이동 · 회전 (Δ)").strong());
        ui.horizontal(|ui| {
            ui.small("기준점:");
            ui.selectable_value(
                &mut state.inspector.batch_pivot,
                RotationPivot::SelectionCenter,
                "선택 중심",
            );
            ui.selectable_value(
                &mut state.inspector.batch_pivot,
                RotationPivot::IndividualOrigins,
                "각 가구 기준",
            );
        });
        ui.add_space(4.0);

        ui.add_enabled_ui(!editable_ids.is_empty(), |ui| {
            let mut delta_pos = state
                .inspector
                .active_multi_drag
                .as_ref()
                .map(|d| d.delta_pos)
                .unwrap_or([0.0; 3]);
            let mut delta_yaw = state
                .inspector
                .active_multi_drag
                .as_ref()
                .map(|d| d.delta_yaw_deg)
                .unwrap_or(0.0);

            let mut started = false;
            let mut stopped = false;
            let mut changed = false;

            egui::Grid::new("mp_multi_delta_grid")
                .num_columns(2)
                .spacing([8.0, 4.0])
                .show(ui, |ui| {
                    for (lbl, idx) in [("ΔX", 0usize), ("ΔY", 1), ("ΔZ", 2)] {
                        ui.label(lbl);
                        let resp = ui.add(
                            egui::DragValue::new(&mut delta_pos[idx])
                                .speed(0.02)
                                .fixed_decimals(3),
                        );
                        started |= resp.drag_started();
                        stopped |= resp.drag_stopped();
                        changed |= resp.changed();
                        ui.end_row();
                    }
                    ui.label("Δ회전");
                    let resp = ui.add(
                        egui::DragValue::new(&mut delta_yaw)
                            .speed(0.5)
                            .fixed_decimals(1)
                            .suffix("°"),
                    );
                    started |= resp.drag_started();
                    stopped |= resp.drag_stopped();
                    changed |= resp.changed();
                    ui.end_row();
                });

            emit_multi_transform_gesture(
                MultiGestureInput {
                    editable_ids,
                    scope,
                    delta_pos,
                    delta_yaw,
                    started,
                    changed,
                    stopped,
                },
                state,
                data,
                commands,
            );

            ui.add_space(4.0);
            draw_nudge_controls(ui, data, commands);
        });
    });
}

struct MultiGestureInput<'a> {
    editable_ids: &'a [ObjectId],
    scope: ZoneScope,
    delta_pos: [f32; 3],
    delta_yaw: f32,
    started: bool,
    changed: bool,
    stopped: bool,
}

fn compute_multi_preview(drag: &ActiveMultiDrag) -> Vec<(ObjectId, Transform3D)> {
    let delta_rad = drag.delta_yaw_deg.to_radians();
    let (sin_d, cos_d) = delta_rad.sin_cos();
    let pivot_xz = if drag.pivot == RotationPivot::SelectionCenter && !drag.initial.is_empty() {
        let mut sx = 0.0f32;
        let mut sz = 0.0f32;
        for (_, tf) in &drag.initial {
            sx += tf.pos[0];
            sz += tf.pos[2];
        }
        let n = drag.initial.len() as f32;
        Some([sx / n, sz / n])
    } else {
        None
    };

    let d = glam::Vec3::from_array(drag.delta_pos);
    drag.initial
        .iter()
        .map(|&(id, orig)| {
            let mut next = orig;
            let yaw_for_space = match drag.space {
                CoordSpace::World => 0.0,
                CoordSpace::Local => orig.rotation_rad,
            };
            let rot = glam::Quat::from_rotation_y(yaw_for_space);
            let shifted = glam::Vec3::from_array(orig.pos) + rot * d;
            next.pos = shifted.to_array();
            if delta_rad.abs() > 1e-6 {
                next.rotation_rad = normalize_yaw(orig.rotation_rad + delta_rad);
                if let Some([px, pz]) = pivot_xz {
                    let dx = next.pos[0] - px;
                    let dz = next.pos[2] - pz;
                    next.pos[0] = px + dx * cos_d + dz * sin_d;
                    next.pos[2] = pz - dx * sin_d + dz * cos_d;
                }
            }
            (id, next)
        })
        .collect()
}

fn emit_multi_transform_gesture(
    input: MultiGestureInput<'_>,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    if input.started {
        let initial: Vec<(ObjectId, Transform3D)> = data
            .session
            .document
            .scope_objects(input.scope)
            .iter()
            .filter(|o| input.editable_ids.contains(&o.id))
            .map(|o| (o.id, o.transform))
            .collect();
        state.inspector.active_multi_drag = Some(ActiveMultiDrag {
            initial,
            pivot: state.inspector.batch_pivot,
            space: data.coord_space,
            delta_pos: [0.0; 3],
            delta_yaw_deg: 0.0,
        });
        commands.push(EditorUiCommand::BeginTransformGesture {
            label: "Transform selection".to_owned(),
        });
    }
    if input.changed {
        if let Some(drag) = state.inspector.active_multi_drag.as_mut() {
            drag.delta_pos = input.delta_pos;
            drag.delta_yaw_deg = input.delta_yaw;
            let entries = compute_multi_preview(drag);
            commands.push(EditorUiCommand::PreviewTransformGesture { entries });
        } else {
            if input.delta_pos.iter().any(|&v| v.abs() > 1e-6) {
                commands.push(EditorUiCommand::TranslateSelected {
                    delta: input.delta_pos,
                    space: data.coord_space,
                    merge: false,
                });
            }
            if input.delta_yaw.abs() > 1e-4 {
                commands.push(EditorUiCommand::RotateSelected {
                    delta_rad: input.delta_yaw.to_radians(),
                    pivot: state.inspector.batch_pivot,
                });
            }
        }
    }
    if input.stopped && state.inspector.active_multi_drag.take().is_some() {
        commands.push(EditorUiCommand::CommitTransformGesture);
    }
}

fn draw_multi_align_distribute_mirror_card(
    ui: &mut egui::Ui,
    editable_count: usize,
    state: &mut EditorUiState,
    commands: &mut Vec<EditorUiCommand>,
) {
    card_frame(false).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new("정렬 · 균등 분배 · 대칭").strong());
        ui.add_space(4.0);

        ui.add_enabled_ui(editable_count >= 2, |ui| {
            egui::Grid::new("mp_align_grid")
                .num_columns(4)
                .spacing([4.0, 4.0])
                .show(ui, |ui| {
                    for (lbl, axis) in [
                        ("정렬 X", Axis::X),
                        ("정렬 Y", Axis::Y),
                        ("정렬 Z", Axis::Z),
                    ] {
                        ui.small(lbl);
                        if ui.small_button("Min").clicked() {
                            commands.push(EditorUiCommand::AlignSelected {
                                axis,
                                mode: AlignMode::Min,
                            });
                        }
                        if ui.small_button("Center").clicked() {
                            commands.push(EditorUiCommand::AlignSelected {
                                axis,
                                mode: AlignMode::Center,
                            });
                        }
                        if ui.small_button("Max").clicked() {
                            commands.push(EditorUiCommand::AlignSelected {
                                axis,
                                mode: AlignMode::Max,
                            });
                        }
                        ui.end_row();
                    }
                });
        });

        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.small("균등 분배:");
            ui.add_enabled_ui(editable_count >= 3, |ui| {
                for (lbl, axis) in [("X", Axis::X), ("Y", Axis::Y), ("Z", Axis::Z)] {
                    if ui.small_button(lbl).clicked() {
                        commands.push(EditorUiCommand::DistributeSelected { axis });
                    }
                }
            });
        });

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.small("대칭:");
            ui.add_enabled_ui(editable_count >= 1, |ui| {
                if ui.small_button("좌우 반전 (X)").clicked() {
                    commands.push(EditorUiCommand::MirrorSelected {
                        axis: Axis::X,
                        mirror_rotation: state.inspector.batch_mirror_rotation,
                    });
                }
                if ui.small_button("앞뒤 반전 (Z)").clicked() {
                    commands.push(EditorUiCommand::MirrorSelected {
                        axis: Axis::Z,
                        mirror_rotation: state.inspector.batch_mirror_rotation,
                    });
                }
            });
            ui.checkbox(&mut state.inspector.batch_mirror_rotation, "회전 반전");
        });
    });
}

fn draw_multi_batch_dye_card(
    ui: &mut egui::Ui,
    can_edit: bool,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    card_frame(false).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new("일괄 염색").strong());
        ui.add_enabled_ui(can_edit, |ui| {
            let dye_env = DyePickerEnv {
                catalog: data.catalog,
                presets_root: data.repo.root(),
            };
            if let Some(stain) = draw_stain_swatch_popover(
                ui,
                "mp_insp_batch_dye",
                0,
                DyeSearchSlot::Inspector,
                state,
                &dye_env,
            ) {
                commands.push(EditorUiCommand::DyeSelected { stain });
            }
        });
    });
}
