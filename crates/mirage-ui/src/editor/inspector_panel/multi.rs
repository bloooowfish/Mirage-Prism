use egui::{RichText, Vec2};

use crate::housing_scene::ids::{ObjectId, ZoneScope};
use crate::i18n::UiLanguage;
use mirage_housing::editor::document::Transform3D;
use mirage_housing::editor::selection::SelectionGroupSummary;
use mirage_housing::editor::transforms::{
    AlignMode, Axis, RotationPivot, compute_multi_absolute_axis_preview,
    compute_multi_absolute_yaw_preview, compute_multi_transform_preview, shared_axis_value,
    shared_yaw_deg,
};

use super::super::dye_picker::{DyePickerEnv, draw_batch_stain_swatch_popover, shared_stain};
use super::super::icons::IconKind;
use super::super::theme::{
    self, AXIS_X, AXIS_Y, AXIS_Z, ButtonTone, GLASS_MUTED, GLASS_TEXT, GLASS_WARN_TEXT, sp,
};
use super::super::{
    AbsoluteDragTarget, ActiveMultiAbsDrag, ActiveMultiDrag, AppearanceCmd, EditorUiCommand,
    EditorUiContext, EditorUiState, MultiTransformMode, SelectionCmd, TransformCmd,
};
use super::stepper::{
    TransformTableSpec, draw_axis_letter_cell, draw_axis_prefixed_label, draw_axis_toned_button,
    draw_fixed_label, draw_rot_label_cell, draw_transform_stepper_table, draw_trash_count_button,
};
use super::vm::{MultiHeaderMeta, group_action_buttons};

pub(super) fn draw_multi_inspector(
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
    let group_summary = SelectionGroupSummary::from_selection(
        &data.session.document,
        scope,
        data.session.selection.ordered_ids(),
    );
    let group_btns = group_action_buttons(&group_summary, true);

    draw_multi_header_card(
        ui,
        MultiHeaderMeta {
            count,
            locked_count,
            editable_count: editable_ids.len(),
            next_group_id: data.session.document.next_group_id.max(1),
            group_btns,
        },
        state,
        commands,
    );
    ui.add_space(sp::S);
    draw_multi_transform_card(ui, &editable_ids, scope, state, data, commands);
    ui.add_space(sp::S);
    draw_multi_align_distribute_mirror_card(ui, editable_ids.len(), state, commands);
    ui.add_space(sp::S);
    draw_multi_vfx_card(ui, &editable_ids, scope, state, data, commands);
    draw_multi_batch_dye_card(ui, &editable_ids, scope, state, data, commands);
}

fn draw_multi_header_card(
    ui: &mut egui::Ui,
    meta: MultiHeaderMeta,
    state: &mut EditorUiState,
    commands: &mut Vec<EditorUiCommand>,
) {
    let MultiHeaderMeta {
        count,
        locked_count,
        editable_count,
        next_group_id,
        group_btns,
    } = meta;
    let lang = state.prefs.ui_lang;
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        let count_str = count.to_string();
        let sel_title = lang.tf("inspector.multi_selected_title", &[("count", &count_str)]);
        ui.add(egui::Label::new(RichText::new(sel_title).strong().color(GLASS_TEXT)).truncate());
        if locked_count > 0 {
            let locked_str = locked_count.to_string();
            let locked_note = lang.tf("inspector.multi_locked_excluded", &[("count", &locked_str)]);
            ui.add(
                egui::Label::new(RichText::new(locked_note).small().color(GLASS_WARN_TEXT)).wrap(),
            );
        }
        ui.add_space(sp::S);

        let mut delete_clicked = false;
        egui::Sides::new().show(
            ui,
            |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = sp::XS + 1.0;
                    if let Some(tip_key) = group_btns.group_tip_key
                        && theme::icon_btn(
                            ui,
                            IconKind::Group,
                            ButtonTone::Ghost,
                            true,
                            &state.prefs.keybinds.hint_suffix(
                                crate::keybinds::ShortcutAction::GroupSelection,
                                lang.t(tip_key),
                            ),
                        )
                        .clicked()
                    {
                        let index_str = next_group_id.to_string();
                        commands.push(
                            SelectionCmd::GroupSelected {
                                name: lang
                                    .tf("inspector.default_group_name", &[("index", &index_str)]),
                            }
                            .into(),
                        );
                    }
                    if let Some(tip_key) = group_btns.ungroup_tip_key
                        && theme::icon_btn(
                            ui,
                            IconKind::Ungroup,
                            ButtonTone::Ghost,
                            true,
                            &state.prefs.keybinds.hint_suffix(
                                crate::keybinds::ShortcutAction::UngroupSelection,
                                lang.t(tip_key),
                            ),
                        )
                        .clicked()
                    {
                        commands.push(SelectionCmd::UngroupSelected.into());
                    }
                    if theme::icon_btn(
                        ui,
                        IconKind::Focus,
                        ButtonTone::Ghost,
                        true,
                        &state.prefs.keybinds.hint_suffix(
                            crate::keybinds::ShortcutAction::FocusSelection,
                            lang.t("inspector.focus_selection_tip"),
                        ),
                    )
                    .clicked()
                    {
                        commands.push(SelectionCmd::FocusSelected.into());
                    }
                    if theme::icon_btn(
                        ui,
                        IconKind::Duplicate,
                        ButtonTone::Ghost,
                        true,
                        &state.prefs.keybinds.hint_suffix(
                            crate::keybinds::ShortcutAction::DuplicateSelection,
                            lang.t("inspector.duplicate_selection_tip"),
                        ),
                    )
                    .clicked()
                    {
                        commands.push(SelectionCmd::DuplicateSelected.into());
                    }
                });
            },
            |ui| {
                let del_tip = if editable_count == 0 {
                    lang.t("inspector.all_selected_locked").to_owned()
                } else {
                    state.prefs.keybinds.hint_suffix(
                        crate::keybinds::ShortcutAction::DeleteSelection,
                        lang.t("inspector.delete_selection_tip"),
                    )
                };
                delete_clicked =
                    draw_trash_count_button(ui, editable_count, editable_count > 0, &del_tip)
                        .clicked();
            },
        );
        if delete_clicked {
            commands.push(SelectionCmd::DeleteSelected.into());
        }

        ui.add_space(sp::S);
        let save_lbl = lang.t("inspector.save_design");
        let save_tip = lang.t("inspector.save_design_multi_tip");
        if theme::toned_button(ui, save_lbl, ButtonTone::Secondary, false, true)
            .on_hover_text(save_tip)
            .clicked()
        {
            state.open_save_design_prompt();
        }
    });
}

fn draw_multi_pivot_toggle(ui: &mut egui::Ui, pivot: &mut RotationPivot, lang: UiLanguage) {
    let items = [
        (
            RotationPivot::SelectionCenter,
            lang.t("inspector.pivot_center"),
            lang.t("inspector.pivot_center_tip"),
        ),
        (
            RotationPivot::IndividualOrigins,
            lang.t("inspector.pivot_individual"),
            lang.t("inspector.pivot_individual_tip"),
        ),
    ];
    theme::segmented(ui, pivot, &items);
}

fn draw_multi_transform_mode_toggle(ui: &mut egui::Ui, state: &mut EditorUiState) {
    let lang = state.prefs.ui_lang;
    let items = [
        (
            MultiTransformMode::Relative,
            lang.t("inspector.transform_mode_relative"),
            lang.t("inspector.transform_mode_relative_tip"),
        ),
        (
            MultiTransformMode::Absolute,
            lang.t("inspector.transform_mode_absolute"),
            lang.t("inspector.transform_mode_absolute_tip"),
        ),
    ];
    if theme::segmented(ui, &mut state.inspector.multi_transform_mode, &items) {
        state.inspector.active_multi_drag = None;
        state.inspector.active_multi_abs_drag = None;
    }
}

fn draw_multi_transform_card(
    ui: &mut egui::Ui,
    editable_ids: &[ObjectId],
    scope: ZoneScope,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.prefs.ui_lang;
    let title_key = match state.inspector.multi_transform_mode {
        MultiTransformMode::Relative => "inspector.relative_transform",
        MultiTransformMode::Absolute => "inspector.absolute_transform",
    };
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::section_header(ui, None, lang.t(title_key), |ui| {
            if theme::icon_btn(
                ui,
                IconKind::DropToFloor,
                ButtonTone::Ghost,
                !editable_ids.is_empty(),
                lang.t("inspector.drop_to_floor_tip"),
            )
            .clicked()
            {
                commands.push(TransformCmd::DropSelectedToFloor.into());
            }
        });
        ui.add_space(sp::XS + 1.0);

        draw_multi_transform_mode_toggle(ui, state);
        ui.add_space(sp::S);

        match state.inspector.multi_transform_mode {
            MultiTransformMode::Relative => {
                draw_multi_relative_transform_body(ui, editable_ids, scope, state, data, commands);
            }
            MultiTransformMode::Absolute => {
                draw_multi_absolute_transform_body(ui, editable_ids, scope, state, data, commands);
            }
        }
    });
}

fn draw_multi_relative_transform_body(
    ui: &mut egui::Ui,
    editable_ids: &[ObjectId],
    scope: ZoneScope,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.prefs.ui_lang;
    draw_multi_pivot_toggle(ui, &mut state.inspector.batch_pivot, lang);
    ui.add_space(sp::M);

    let table_spec = TransformTableSpec {
        grid_id: "mp_insp_tf_multi",
        is_relative: true,
        rot_pivot: state.inspector.batch_pivot,
        lang,
    };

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

        let flags = draw_transform_stepper_table(
            ui,
            &table_spec,
            &mut delta_pos,
            &mut delta_yaw,
            data,
            commands,
        );
        emit_multi_transform_gesture(
            MultiGestureInput {
                editable_ids,
                scope,
                delta_pos,
                delta_yaw,
                started: flags.started,
                changed: flags.changed,
                stopped: flags.stopped,
            },
            state,
            data,
            commands,
        );
    });
}

fn editable_object_pairs(
    data: &EditorUiContext<'_>,
    scope: ZoneScope,
    editable_ids: &[ObjectId],
) -> Vec<(ObjectId, Transform3D)> {
    let editable_set: std::collections::HashSet<ObjectId> = editable_ids.iter().copied().collect();
    data.session
        .document
        .scope_objects(scope)
        .iter()
        .filter(|o| editable_set.contains(&o.id))
        .map(|o| (o.id, o.transform))
        .collect()
}

fn abs_preview_entries(
    target: AbsoluteDragTarget,
    initial: &[(ObjectId, Transform3D)],
    val: f32,
) -> Vec<(ObjectId, Transform3D)> {
    match target {
        AbsoluteDragTarget::Axis(axis) => compute_multi_absolute_axis_preview(initial, axis, val),
        AbsoluteDragTarget::Yaw => compute_multi_absolute_yaw_preview(initial, val.to_radians()),
    }
}

fn emit_multi_abs_commit_cmd(
    target: AbsoluteDragTarget,
    val: f32,
    commands: &mut Vec<EditorUiCommand>,
) {
    let cmd = match target {
        AbsoluteDragTarget::Axis(axis) => TransformCmd::SetSelectedAxis { axis, value: val },
        AbsoluteDragTarget::Yaw => TransformCmd::SetSelectedYaw {
            yaw_rad: val.to_radians(),
        },
    };
    commands.push(cmd.into());
}

struct AbsCellSpec<'a> {
    target: AbsoluteDragTarget,
    shared: Option<f32>,
    fallback: f32,
    initial_pairs: &'a [(ObjectId, Transform3D)],
}

fn draw_abs_drag_cell(
    ui: &mut egui::Ui,
    size: Vec2,
    spec: &AbsCellSpec<'_>,
    state: &mut EditorUiState,
    commands: &mut Vec<EditorUiCommand>,
) {
    let AbsCellSpec {
        target,
        shared,
        fallback,
        initial_pairs,
    } = *spec;
    let lang = state.prefs.ui_lang;
    let active_val = state
        .inspector
        .active_multi_abs_drag
        .as_ref()
        .filter(|d| d.target == target)
        .map(|d| d.value);
    let is_mixed_idle = shared.is_none() && active_val.is_none();
    let mut val_f64 = match (active_val, shared) {
        (Some(v), _) | (None, Some(v)) => f64::from(v),
        (None, None) => f64::from(fallback) + 1e-7,
    };
    let is_yaw = target == AbsoluteDragTarget::Yaw;
    let mixed_lbl = lang.t("inspector.mixed_value");
    let drag = egui::DragValue::new(&mut val_f64)
        .speed(if is_yaw { 0.5 } else { 0.02 })
        .custom_formatter(move |v, _| {
            if is_mixed_idle {
                mixed_lbl.to_owned()
            } else if is_yaw {
                format!("{v:.1}°")
            } else {
                format!("{v:.3}")
            }
        })
        .custom_parser(|s| s.trim().trim_end_matches('°').parse::<f64>().ok());

    let resp = ui.add_sized(size, drag);
    if resp.drag_started() {
        state.inspector.active_multi_abs_drag = Some(ActiveMultiAbsDrag {
            target,
            initial: initial_pairs.to_vec(),
            value: fallback,
        });
        commands.push(
            TransformCmd::BeginTransformGesture {
                label: "Set transform".to_owned(),
            }
            .into(),
        );
    }
    if resp.changed() {
        let next_val = val_f64 as f32;
        if let Some(drag_state) = state
            .inspector
            .active_multi_abs_drag
            .as_mut()
            .filter(|d| d.target == target)
        {
            drag_state.value = next_val;
            let entries = abs_preview_entries(target, &drag_state.initial, next_val);
            commands.push(TransformCmd::PreviewTransformGesture { entries }.into());
        } else {
            emit_multi_abs_commit_cmd(target, next_val, commands);
        }
    }
    if resp.drag_stopped() && state.inspector.active_multi_abs_drag.take().is_some() {
        commands.push(TransformCmd::CommitTransformGesture.into());
    }
}

fn draw_multi_absolute_transform_body(
    ui: &mut egui::Ui,
    editable_ids: &[ObjectId],
    scope: ZoneScope,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.prefs.ui_lang;
    let initial_pairs = editable_object_pairs(data, scope, editable_ids);
    let transforms: Vec<Transform3D> = initial_pairs.iter().map(|&(_, tf)| tf).collect();
    let avail_w = ui.available_width();
    let ctrl_h = theme::control_h(ui);

    ui.add_enabled_ui(!initial_pairs.is_empty(), |ui| {
        theme::apply_recessed_input_visuals(ui);
        ui.push_id("mp_insp_tf_multi_abs", |ui| {
            let col_gap = sp::S;
            let axis_w = 11.0f32;
            let inner_gap = sp::XS;
            let col_w = ((avail_w - col_gap * 2.0) / 3.0).floor().max(52.0);
            let axis_drag_w = (col_w - axis_w - inner_gap).max(38.0);
            let specs = [
                ("X", "X (m)", AXIS_X, Axis::X),
                ("Y", "Y (m)", AXIS_Y, Axis::Y),
                ("Z", "Z (m)", AXIS_Z, Axis::Z),
            ];
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for (idx, (letter, tip, color, axis)) in specs.into_iter().enumerate() {
                    if idx > 0 {
                        ui.add_space(col_gap);
                    }
                    draw_axis_letter_cell(ui, Vec2::new(axis_w, ctrl_h), letter, color, tip);
                    ui.add_space(inner_gap);
                    let (shared, fallback) = shared_axis_value(&transforms, axis);
                    draw_abs_drag_cell(
                        ui,
                        Vec2::new(axis_drag_w, ctrl_h),
                        &AbsCellSpec {
                            target: AbsoluteDragTarget::Axis(axis),
                            shared,
                            fallback,
                            initial_pairs: &initial_pairs,
                        },
                        state,
                        commands,
                    );
                }
            });

            ui.add_space(sp::S);
            let rot_label_w = 14.0f32;
            let yaw_drag_w = (avail_w - rot_label_w - sp::S).max(52.0);
            let (shared_yaw, fallback_yaw) = shared_yaw_deg(&transforms);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = sp::S;
                draw_rot_label_cell(
                    ui,
                    Vec2::new(rot_label_w, ctrl_h),
                    lang.t("inspector.rotation_yaw_tip"),
                );
                draw_abs_drag_cell(
                    ui,
                    Vec2::new(yaw_drag_w, ctrl_h),
                    &AbsCellSpec {
                        target: AbsoluteDragTarget::Yaw,
                        shared: shared_yaw,
                        fallback: fallback_yaw,
                        initial_pairs: &initial_pairs,
                    },
                    state,
                    commands,
                );
            });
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
        commands.push(
            TransformCmd::BeginTransformGesture {
                label: "Transform selection".to_owned(),
            }
            .into(),
        );
    }
    if input.changed {
        if let Some(drag) = state.inspector.active_multi_drag.as_mut() {
            drag.delta_pos = input.delta_pos;
            drag.delta_yaw_deg = input.delta_yaw;
            let entries = compute_multi_transform_preview(
                drag.initial.as_slice(),
                drag.pivot,
                drag.space,
                drag.delta_pos,
                drag.delta_yaw_deg,
            );
            commands.push(TransformCmd::PreviewTransformGesture { entries }.into());
        } else {
            if input.delta_pos.iter().any(|&v| v.abs() > 1e-6) {
                commands.push(
                    TransformCmd::TranslateSelected {
                        delta: input.delta_pos,
                        space: data.coord_space,
                        merge: false,
                    }
                    .into(),
                );
            }
            if input.delta_yaw.abs() > 1e-4 {
                commands.push(
                    TransformCmd::RotateSelected {
                        delta_rad: input.delta_yaw.to_radians(),
                        pivot: state.inspector.batch_pivot,
                    }
                    .into(),
                );
            }
        }
    }
    if input.stopped && state.inspector.active_multi_drag.take().is_some() {
        commands.push(TransformCmd::CommitTransformGesture.into());
    }
}

fn draw_multi_align_rows(
    ui: &mut egui::Ui,
    label_w: f32,
    row_h: f32,
    editable_count: usize,
    lang: UiLanguage,
    commands: &mut Vec<EditorUiCommand>,
) {
    let min_lbl = lang.t("inspector.align_min");
    let mid_lbl = lang.t("inspector.align_mid");
    let max_lbl = lang.t("inspector.align_max");
    let align_prefix = lang.t("inspector.align_axis_prefix");
    let align_reason = lang.t("inspector.align_needs_two");
    ui.add_enabled_ui(editable_count >= 2, |ui| {
        for (axis_char, color, axis) in [
            ("X", AXIS_X, Axis::X),
            ("Y", AXIS_Y, Axis::Y),
            ("Z", AXIS_Z, Axis::Z),
        ] {
            let (min_tip, mid_tip, max_tip) = if axis == Axis::Y {
                (
                    lang.t("inspector.align_y_min_tip").to_owned(),
                    lang.t("inspector.align_y_mid_tip").to_owned(),
                    lang.t("inspector.align_y_max_tip").to_owned(),
                )
            } else {
                (
                    lang.tf("inspector.align_min_tip", &[("axis", axis_char)]),
                    lang.tf("inspector.align_mid_tip", &[("axis", axis_char)]),
                    lang.tf("inspector.align_max_tip", &[("axis", axis_char)]),
                )
            };
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = sp::S;
                draw_axis_prefixed_label(
                    ui,
                    Vec2::new(label_w, row_h),
                    align_prefix,
                    axis_char,
                    color,
                );
                for (text, tip, mode) in [
                    (min_lbl, min_tip, AlignMode::Min),
                    (mid_lbl, mid_tip, AlignMode::Center),
                    (max_lbl, max_tip, AlignMode::Max),
                ] {
                    if theme::toned_button(ui, text, ButtonTone::Secondary, false, true)
                        .on_hover_text(tip)
                        .on_disabled_hover_text(align_reason)
                        .clicked()
                    {
                        commands.push(TransformCmd::AlignSelected { axis, mode }.into());
                    }
                }
            });
        }
    });
}

fn draw_multi_align_distribute_mirror_card(
    ui: &mut egui::Ui,
    editable_count: usize,
    state: &mut EditorUiState,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.prefs.ui_lang;
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        egui::CollapsingHeader::new(
            RichText::new(lang.t("inspector.align_distribute_mirror"))
                .small()
                .strong()
                .color(GLASS_MUTED),
        )
        .id_salt("mp_insp_batch_adm")
        .default_open(false)
        .show(ui, |ui| {
            ui.add_space(sp::S);
            let row_h = theme::control_h(ui);
            let align_prefix = lang.t("inspector.align_axis_prefix");
            let align_x = format!("{align_prefix}X");
            let align_y = format!("{align_prefix}Y");
            let align_z = format!("{align_prefix}Z");
            let label_w = (theme::measure_max_label_width(
                ui,
                &[
                    align_x.as_str(),
                    align_y.as_str(),
                    align_z.as_str(),
                    lang.t("inspector.distribute_label"),
                    lang.t("inspector.mirror_label"),
                ],
            ) + sp::S)
                .ceil()
                .max(46.0);

            ui.spacing_mut().item_spacing.y = sp::S;
            draw_multi_align_rows(ui, label_w, row_h, editable_count, lang, commands);

            ui.add_space(sp::S);
            ui.add_enabled_ui(editable_count >= 3, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = sp::S;
                    draw_fixed_label(
                        ui,
                        Vec2::new(label_w, row_h),
                        lang.t("inspector.distribute_label"),
                        GLASS_MUTED,
                    );
                    for (lbl, color, axis) in [
                        ("X", AXIS_X, Axis::X),
                        ("Y", AXIS_Y, Axis::Y),
                        ("Z", AXIS_Z, Axis::Z),
                    ] {
                        let dist_tip = if editable_count >= 3 {
                            lang.tf("inspector.distribute_tip", &[("axis", lbl)])
                        } else {
                            lang.t("inspector.distribute_needs_three").to_owned()
                        };
                        if draw_axis_toned_button(ui, lbl, color, &dist_tip).clicked() {
                            commands.push(TransformCmd::DistributeSelected { axis }.into());
                        }
                    }
                });
            });

            ui.add_space(sp::S);
            ui.add_enabled_ui(editable_count >= 1, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = sp::S;
                    draw_fixed_label(
                        ui,
                        Vec2::new(label_w, row_h),
                        lang.t("inspector.mirror_label"),
                        GLASS_MUTED,
                    );
                    for (lbl, tip, axis) in [
                        (
                            lang.t("inspector.flip_x"),
                            lang.t("inspector.flip_x_tip"),
                            Axis::X,
                        ),
                        (
                            lang.t("inspector.flip_z"),
                            lang.t("inspector.flip_z_tip"),
                            Axis::Z,
                        ),
                    ] {
                        if theme::toned_button(ui, lbl, ButtonTone::Secondary, false, true)
                            .on_hover_text(tip)
                            .on_disabled_hover_text(lang.t("inspector.all_selected_locked"))
                            .clicked()
                        {
                            commands.push(
                                TransformCmd::MirrorSelected {
                                    axis,
                                    mirror_rotation: state.inspector.batch_mirror_rotation,
                                }
                                .into(),
                            );
                        }
                    }
                });
            });

            ui.add_space(sp::XS);
            ui.checkbox(
                &mut state.inspector.batch_mirror_rotation,
                lang.t("inspector.mirror_rotation"),
            )
            .on_hover_text(lang.t("inspector.mirror_rotation_tip"));
        });
    });
}

fn draw_multi_vfx_card(
    ui: &mut egui::Ui,
    editable_ids: &[ObjectId],
    scope: ZoneScope,
    state: &EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let editable_set: std::collections::HashSet<ObjectId> = editable_ids.iter().copied().collect();
    let mut vfx_ids = Vec::new();
    let mut enabled_cnt = 0usize;
    let mut disabled_cnt = 0usize;
    for obj in data.session.document.scope_objects(scope) {
        if !editable_set.contains(&obj.id) {
            continue;
        }
        let has_vfx = data
            .catalog
            .and_then(|c| c.furniture_by_catalog(scope, obj.catalog_id))
            .is_some_and(|e| e.has_vfx);
        if has_vfx || obj.vfx_disabled {
            vfx_ids.push(obj.id);
            if obj.vfx_disabled {
                disabled_cnt += 1;
            } else {
                enabled_cnt += 1;
            }
        }
    }
    if vfx_ids.is_empty() {
        return;
    }

    let lang = state.prefs.ui_lang;
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::section_header(ui, None, lang.t("inspector.batch_effects"), |_| {});
        ui.add_space(sp::XS + 1.0);
        let all_on = disabled_cnt == 0;
        let all_off = enabled_cnt == 0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = sp::S;
            if theme::toned_button(
                ui,
                lang.t("inspector.enable_all"),
                ButtonTone::Secondary,
                all_on,
                true,
            )
            .clicked()
            {
                commands.push(
                    SelectionCmd::SetObjectsVfxDisabled {
                        ids: vfx_ids.clone(),
                        vfx_disabled: false,
                    }
                    .into(),
                );
            }
            if theme::toned_button(
                ui,
                lang.t("inspector.disable_all"),
                ButtonTone::Secondary,
                all_off,
                true,
            )
            .clicked()
            {
                commands.push(
                    SelectionCmd::SetObjectsVfxDisabled {
                        ids: vfx_ids,
                        vfx_disabled: true,
                    }
                    .into(),
                );
            }
        });
    });
    ui.add_space(sp::S);
}

fn draw_multi_batch_dye_card(
    ui: &mut egui::Ui,
    editable_ids: &[ObjectId],
    scope: ZoneScope,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.prefs.ui_lang;
    let editable_set: std::collections::HashSet<ObjectId> = editable_ids.iter().copied().collect();
    let mut eligible_stains = Vec::new();
    let mut undyeable_count = 0usize;
    for obj in data
        .session
        .document
        .scope_objects(scope)
        .iter()
        .filter(|obj| editable_set.contains(&obj.id))
    {
        let dyeable =
            mirage_housing::editor::is_furniture_dyeable(data.catalog, scope, obj.catalog_id);
        if dyeable || obj.stain != 0 {
            eligible_stains.push(obj.stain);
        } else {
            undyeable_count += 1;
        }
    }
    let shared = shared_stain(eligible_stains.iter().copied());
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::section_header(ui, None, lang.t("inspector.batch_dye"), |_| {});
        ui.add_space(sp::XS + 1.0);
        if !editable_ids.is_empty() && eligible_stains.is_empty() {
            ui.colored_label(GLASS_MUTED, lang.t("inspector.batch_dye_none_supported"));
            return;
        }
        ui.add_enabled_ui(shared.is_some(), |ui| {
            let dye_env = DyePickerEnv {
                catalog: data.catalog,
            };
            if let Some(stain) = draw_batch_stain_swatch_popover(
                ui,
                "mp_insp_batch_dye",
                shared.flatten(),
                state,
                &dye_env,
            ) && shared != Some(Some(stain))
            {
                commands.push(AppearanceCmd::DyeSelected { stain }.into());
            }
        });
        if undyeable_count > 0 {
            ui.add_space(sp::XS);
            let dyeable = eligible_stains.len().to_string();
            let skipped = undyeable_count.to_string();
            ui.add(
                egui::Label::new(
                    egui::RichText::new(lang.tf(
                        "inspector.batch_dye_partial_note",
                        &[("dyeable", &dyeable), ("skipped", &skipped)],
                    ))
                    .small()
                    .color(GLASS_MUTED),
                )
                .wrap(),
            );
        }
    });
}
