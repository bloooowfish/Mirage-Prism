use egui::{CornerRadius, Frame, Margin, RichText, Stroke, Vec2};

use crate::catalog::types::{FurnitureEntry, PlacementCategory, SpecialBehavior};
use crate::housing_scene::ids::{ObjectId, ZoneScope};
use crate::i18n::UiLanguage;
use mirage_housing::editor::document::{PlacedObject, Transform3D, normalize_yaw};
use mirage_housing::editor::selection::SelectionGroupSummary;
use mirage_housing::editor::transforms::RotationPivot;
use mirage_housing::editor::validation::ValidationIssue;

use super::super::dye_picker::{DyePickerEnv, DyeSearchSlot, draw_stain_swatch_popover};
use super::super::icons::IconKind;
use super::super::theme::{
    self, ButtonTone, GLASS_DANGER, GLASS_DANGER_BG, GLASS_MUTED, GLASS_TEXT, GLASS_TEXT_DIM,
    GLASS_WARN_TEXT, Thumb, paint_inline_icon_label, radius, sp,
};
use super::super::validation_text::{format_validation_issue, issue_prefix};
use super::super::{
    ActiveSingleDrag, AppearanceCmd, EditorUiCommand, EditorUiContext, EditorUiState, SelectionCmd,
    TransformCmd, WorkspaceCmd, draw_icon_tile,
};
use super::aquarium::draw_aquarium_editor;
use super::material_slot::draw_material_slot_editor;
use super::npc_permit::draw_npc_permit_editor;
use super::sgb_switch::draw_state_and_effects_card;
use super::stepper::{TransformTableSpec, draw_transform_stepper_table};
use super::vm::{format_single_header_caption, group_action_buttons, is_object_effectively_locked};

pub(super) fn draw_single_inspector(
    ui: &mut egui::Ui,
    obj: &PlacedObject,
    scope: ZoneScope,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let catalog = data.catalog;
    let entry = catalog.and_then(|c| c.furniture_by_catalog(scope, obj.catalog_id));
    let is_locked = is_object_effectively_locked(obj, data, scope);

    draw_single_header_card(ui, obj, entry, is_locked, state, data, commands);
    if let Some(report) = data.validation {
        let issues = report.issues_for(obj.id);
        if !issues.is_empty() {
            ui.add_space(sp::S);
            draw_single_validation_card(ui, issues, scope, state.prefs.ui_lang, data);
        }
    }
    ui.add_space(sp::S);
    draw_single_transform_card(ui, obj, is_locked, state, data, commands);
    ui.add_space(sp::S);
    draw_single_stain_card(ui, obj, entry, is_locked, state, data, commands);
    ui.add_space(sp::S);
    draw_single_special_card(ui, obj, entry, is_locked, state, data, commands);
}

fn draw_single_validation_card(
    ui: &mut egui::Ui,
    issues: &[ValidationIssue],
    scope: ZoneScope,
    lang: UiLanguage,
    data: &EditorUiContext<'_>,
) {
    let fill = GLASS_DANGER_BG;
    let stroke = GLASS_DANGER.gamma_multiply(0.55);
    let title = lang.t("inspector.validation_violation");
    let title_col = GLASS_DANGER;
    Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, stroke))
        .corner_radius(CornerRadius::same(radius::CARD))
        .inner_margin(Margin::symmetric(sp::L as i8, sp::M as i8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = sp::XS + 1.0;
            ui.add(egui::Label::new(RichText::new(title).small().strong().color(title_col)).wrap());
            for issue in issues {
                let prefix = issue_prefix(issue.severity);
                let detail = format_validation_issue(
                    issue,
                    lang,
                    data.catalog,
                    scope,
                    &data.session.document,
                );
                ui.add(
                    egui::Label::new(
                        RichText::new(format!("{prefix} {detail}"))
                            .small()
                            .color(GLASS_DANGER),
                    )
                    .wrap(),
                );
            }
        });
}

fn draw_wall_snap_quick_toggle(
    ui: &mut egui::Ui,
    lang: UiLanguage,
    auto_attach_wall_mounted: bool,
    commands: &mut Vec<EditorUiCommand>,
) {
    let tone = if auto_attach_wall_mounted {
        ButtonTone::Primary
    } else {
        ButtonTone::Ghost
    };
    let tip = if auto_attach_wall_mounted {
        lang.t("inspector.wall_snap_on_tip")
    } else {
        lang.t("inspector.wall_snap_off_tip")
    };
    if theme::icon_btn(ui, IconKind::WallSnap, tone, true, tip).clicked() {
        commands.push(WorkspaceCmd::SetAutoAttachWallMounted(!auto_attach_wall_mounted).into());
    }
}

fn draw_single_header_card(
    ui: &mut egui::Ui,
    obj: &PlacedObject,
    entry: Option<&FurnitureEntry>,
    is_locked: bool,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.prefs.ui_lang;
    let is_wall_mounted = entry.is_some_and(|e| e.category == PlacementCategory::WallMounted);
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Min), |ui| {
            ui.spacing_mut().item_spacing.x = sp::M;
            let icon_id = entry.map_or(0, |e| e.icon_id);
            draw_icon_tile(
                ui,
                data.icon_atlas,
                data.icon_atlas_texture_id,
                data.frame_index,
                icon_id,
                Vec2::splat(theme::thumb(Thumb::Card)),
            );
            let title = if !obj.label.trim().is_empty() {
                obj.label.as_str()
            } else {
                entry
                    .map(|e| e.name.as_str())
                    .unwrap_or_else(|| lang.t("inspector.unknown_item"))
            };
            let (caption, caption_tip) = format_single_header_caption(obj, entry, lang);
            let wall_btn_w = if is_wall_mounted {
                theme::icon_btn_side(ui) + sp::M
            } else {
                0.0
            };
            let text_col_w = (ui.available_width() - wall_btn_w).max(24.0);
            ui.allocate_ui_with_layout(
                Vec2::new(text_col_w, 0.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.set_width(text_col_w);
                    ui.add(
                        egui::Label::new(RichText::new(title).strong().color(GLASS_TEXT))
                            .truncate(),
                    )
                    .on_hover_text(title);
                    let cap_resp = ui.add(
                        egui::Label::new(RichText::new(caption).small().color(GLASS_MUTED))
                            .truncate(),
                    );
                    if let Some(tip) = caption_tip.as_deref() {
                        cap_resp.on_hover_text(tip);
                    }
                },
            );
            if is_wall_mounted {
                draw_wall_snap_quick_toggle(ui, lang, data.auto_attach_wall_mounted, commands);
            }
        });

        ui.add_space(sp::S);
        let single_group = SelectionGroupSummary::from_selection(
            &data.session.document,
            data.session.active_scope(),
            &[obj.id],
        );
        let group_btns = group_action_buttons(&single_group, false);
        draw_single_quick_action_strip(
            ui,
            obj,
            is_locked,
            group_btns.ungroup_tip_key,
            state,
            commands,
        );

        if entry.is_none() && data.catalog.is_some() {
            ui.add_space(sp::S);
            let missing_msg = lang.t("inspector.missing_client_item");
            ui.colored_label(GLASS_WARN_TEXT, RichText::new(missing_msg).small());
        }

        ui.add_space(sp::S);
        let save_lbl = lang.t("inspector.save_design");
        let save_tip = lang.t("inspector.save_design_single_tip");
        if theme::toned_button(ui, save_lbl, ButtonTone::Secondary, false, true)
            .on_hover_text(save_tip)
            .clicked()
        {
            state.open_save_design_prompt();
        }
    });
}

fn draw_single_quick_action_strip(
    ui: &mut egui::Ui,
    obj: &PlacedObject,
    is_locked: bool,
    ungroup_tip_key: Option<&'static str>,
    state: &EditorUiState,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.prefs.ui_lang;
    let kb = &state.prefs.keybinds;
    let mut delete_clicked = false;
    egui::Sides::new().show(
        ui,
        |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = sp::XS + 1.0;
                if theme::icon_btn(
                    ui,
                    IconKind::Focus,
                    ButtonTone::Ghost,
                    true,
                    &kb.hint_suffix(
                        crate::keybinds::ShortcutAction::FocusSelection,
                        lang.t("inspector.focus_item_tip"),
                    ),
                )
                .clicked()
                {
                    commands.push(SelectionCmd::FocusObject(obj.id).into());
                }

                let (eye_icon, eye_tone, eye_tip) = if obj.hidden {
                    (
                        IconKind::EyeOff,
                        ButtonTone::Secondary,
                        lang.t("inspector.show_item_tip"),
                    )
                } else {
                    (
                        IconKind::Eye,
                        ButtonTone::Ghost,
                        lang.t("inspector.hide_item_tip"),
                    )
                };
                if theme::icon_btn(ui, eye_icon, eye_tone, true, eye_tip).clicked() {
                    commands.push(
                        SelectionCmd::ToggleObjectHidden {
                            id: obj.id,
                            hidden: !obj.hidden,
                        }
                        .into(),
                    );
                }

                let (lock_icon, lock_tone, lock_tip) = if obj.locked {
                    (
                        IconKind::Lock,
                        ButtonTone::Secondary,
                        lang.t("inspector.unlock_item_tip"),
                    )
                } else {
                    (
                        IconKind::Unlock,
                        ButtonTone::Ghost,
                        lang.t("inspector.lock_item_tip"),
                    )
                };
                if theme::icon_btn(ui, lock_icon, lock_tone, true, lock_tip).clicked() {
                    commands.push(
                        SelectionCmd::ToggleObjectLocked {
                            id: obj.id,
                            locked: !obj.locked,
                        }
                        .into(),
                    );
                }

                if theme::icon_btn(
                    ui,
                    IconKind::Duplicate,
                    ButtonTone::Ghost,
                    true,
                    &kb.hint_suffix(
                        crate::keybinds::ShortcutAction::DuplicateSelection,
                        lang.t("inspector.duplicate_item_tip"),
                    ),
                )
                .clicked()
                {
                    commands.push(SelectionCmd::DuplicateSelected.into());
                }
                if let Some(tip_key) = ungroup_tip_key
                    && theme::icon_btn(
                        ui,
                        IconKind::Ungroup,
                        ButtonTone::Ghost,
                        true,
                        &kb.hint_suffix(
                            crate::keybinds::ShortcutAction::UngroupSelection,
                            lang.t(tip_key),
                        ),
                    )
                    .clicked()
                {
                    commands.push(SelectionCmd::UngroupSelected.into());
                }
            });
        },
        |ui| {
            delete_clicked = theme::icon_btn(
                ui,
                IconKind::Trash,
                ButtonTone::Danger,
                !is_locked,
                &kb.hint_suffix(
                    crate::keybinds::ShortcutAction::DeleteSelection,
                    lang.t("inspector.delete_item_tip"),
                ),
            )
            .clicked();
        },
    );
    if delete_clicked {
        commands.push(SelectionCmd::DeleteObjects(vec![obj.id]).into());
    }
}

fn draw_single_transform_card(
    ui: &mut egui::Ui,
    obj: &PlacedObject,
    is_locked: bool,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.prefs.ui_lang;
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::section_header(ui, None, lang.t("inspector.position_rotation"), |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = sp::S;
                if is_locked {
                    paint_inline_icon_label(
                        ui,
                        IconKind::Lock,
                        lang.t("inspector.locked_badge"),
                        GLASS_TEXT_DIM,
                    );
                }
                if theme::icon_btn(
                    ui,
                    IconKind::DropToFloor,
                    ButtonTone::Ghost,
                    !is_locked,
                    lang.t("inspector.drop_to_floor_tip"),
                )
                .clicked()
                {
                    commands.push(TransformCmd::DropSelectedToFloor.into());
                }
            });
        });
        ui.add_space(sp::XS + 1.0);

        let mut tf = state
            .inspector
            .active_single_drag
            .as_ref()
            .filter(|d| d.object_id == obj.id)
            .map(|d| d.working)
            .unwrap_or(obj.transform);

        let table_spec = TransformTableSpec {
            grid_id: "mp_insp_tf_single",
            is_relative: false,
            rot_pivot: RotationPivot::IndividualOrigins,
            lang,
        };

        ui.add_enabled_ui(!is_locked, |ui| {
            let mut yaw_deg = tf.rotation_rad.to_degrees();
            let flags = draw_transform_stepper_table(
                ui,
                &table_spec,
                &mut tf.pos,
                &mut yaw_deg,
                data,
                commands,
            );
            if flags.changed {
                tf.rotation_rad = normalize_yaw(yaw_deg.to_radians());
            }
            emit_single_transform_gesture(
                obj.id,
                tf,
                flags.started,
                flags.changed,
                flags.stopped,
                state,
                commands,
            );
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
        commands.push(
            TransformCmd::BeginTransformGesture {
                label: "Transform furniture".to_owned(),
            }
            .into(),
        );
    }
    if changed {
        if let Some(drag) = state
            .inspector
            .active_single_drag
            .as_mut()
            .filter(|d| d.object_id == id)
        {
            drag.working = next_tf;
            commands.push(
                TransformCmd::PreviewTransformGesture {
                    entries: vec![(id, next_tf)],
                }
                .into(),
            );
        } else {
            commands.push(
                TransformCmd::SetObjectTransform {
                    id,
                    transform: next_tf,
                }
                .into(),
            );
        }
    }
    if stopped && state.inspector.active_single_drag.take().is_some() {
        commands.push(TransformCmd::CommitTransformGesture.into());
    }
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
    let lang = state.prefs.ui_lang;
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::section_header(ui, None, lang.t("inspector.dye"), |_| {});
        ui.add_space(sp::XS + 1.0);
        let dyeable = entry.is_none_or(|e| e.dye_count > 0) || obj.stain != 0;
        if !dyeable {
            ui.colored_label(GLASS_MUTED, lang.t("inspector.dye_unsupported"));
            return;
        }
        ui.add_enabled_ui(!is_locked, |ui| {
            let dye_env = DyePickerEnv {
                catalog: data.catalog,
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
                commands.push(AppearanceCmd::DyeSelected { stain }.into());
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
    let lang = state.prefs.ui_lang;
    let special = entry.map(|e| e.special).unwrap_or(SpecialBehavior::None);
    let switch_spec = entry.map(|e| e.sgb_switch).unwrap_or_default();
    let has_switch =
        switch_spec.has_switch() || matches!(special, SpecialBehavior::InteractiveSwitch);
    let has_vfx = entry.is_some_and(|e| e.has_vfx) || obj.vfx_disabled;
    let has_specific = matches!(
        special,
        SpecialBehavior::Aquarium { .. }
            | SpecialBehavior::MaterialSlot { .. }
            | SpecialBehavior::NpcPermit { .. }
    );

    if has_specific {
        theme::section_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add_enabled_ui(!is_locked, |ui| match special {
                SpecialBehavior::Aquarium { tier } => {
                    draw_aquarium_editor(ui, obj, tier, state, data, commands);
                }
                SpecialBehavior::MaterialSlot { vase_kind } => {
                    draw_material_slot_editor(ui, obj, vase_kind, state, data, commands);
                }
                SpecialBehavior::NpcPermit { npc_list_id } => {
                    draw_npc_permit_editor(ui, obj, npc_list_id, state, data, commands);
                }
                _ => {}
            });
        });
        ui.add_space(sp::S);
    }
    if has_switch || has_vfx {
        theme::section_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            draw_state_and_effects_card(ui, obj, entry, is_locked, lang, commands);
        });
    }
}
