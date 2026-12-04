use egui::{RichText, Vec2};

use crate::housing_scene::ids::{ObjectId, ZoneScope};
use crate::i18n::UiLanguage;
use mirage_housing::editor::document::Transform3D;
use mirage_housing::editor::selection::SelectionGroupSummary;
use mirage_housing::editor::transforms::{
    AlignMode, Axis, RotationPivot, compute_multi_transform_preview,
};

use super::super::dye_picker::{DyePickerEnv, draw_batch_stain_swatch_popover, shared_stain};
use super::super::icons::IconKind;
use super::super::theme::{
    self, AXIS_X, AXIS_Y, AXIS_Z, ButtonTone, GLASS_MUTED, GLASS_TEXT, GLASS_WARN_TEXT, sp,
};
use super::super::{
    ActiveMultiDrag, AppearanceCmd, EditorUiCommand, EditorUiContext, EditorUiState, SelectionCmd,
    TransformCmd,
};
use super::stepper::{
    TransformTableSpec, draw_axis_prefixed_label, draw_axis_toned_button, draw_fixed_label,
    draw_transform_stepper_table, draw_trash_count_button,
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
            has_editable: !editable_ids.is_empty(),
            next_group_id: data.session.document.next_group_id.max(1),
            group_btns,
        },
        state,
        commands,
    );
    ui.add_space(sp::S);
    draw_multi_relative_transform_card(ui, &editable_ids, scope, state, data, commands);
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
        has_editable,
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
                let del_tip = state.prefs.keybinds.hint_suffix(
                    crate::keybinds::ShortcutAction::DeleteSelection,
                    lang.t("inspector.delete_selection_tip"),
                );
                delete_clicked =
                    draw_trash_count_button(ui, count, has_editable, &del_tip).clicked();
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

fn draw_multi_relative_transform_card(
    ui: &mut egui::Ui,
    editable_ids: &[ObjectId],
    scope: ZoneScope,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.prefs.ui_lang;
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::section_header(ui, None, lang.t("inspector.relative_transform"), |ui| {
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
    let shared = shared_stain(
        data.session
            .document
            .scope_objects(scope)
            .iter()
            .filter(|obj| editable_set.contains(&obj.id))
            .map(|obj| obj.stain),
    );
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::section_header(ui, None, lang.t("inspector.batch_dye"), |_| {});
        ui.add_space(sp::XS + 1.0);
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
            ) {
                commands.push(AppearanceCmd::DyeSelected { stain }.into());
            }
        });
    });
}
