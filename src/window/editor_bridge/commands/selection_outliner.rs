use super::{CommandDispatchEnv, EditorRuntime};
use crate::editor::command::{EditOp, MergeKey, ObjectFlagsPatch};
use crate::editor::group_ops::{
    build_flag_patches, build_toggle_group_hidden_ops, build_unhide_all_ops,
    delete_unlocked_objects, sync_group_hidden_ops,
};
use crate::housing_scene::ids::{GroupId, ObjectId, ZoneScope};
use crate::i18n::UiLanguage;
use crate::ui::editor::SelectionCmd;

impl EditorRuntime {
    pub(super) fn handle_selection_cmd(
        &mut self,
        cmd: SelectionCmd,
        env: &mut CommandDispatchEnv<'_>,
    ) {
        let now_ms = self.now_ms();
        let scope = self.session.active_scope();
        match cmd {
            SelectionCmd::SelectObjects {
                ids,
                mode,
                drill_down,
            } => {
                let prev = self.session.selection.ordered_ids().to_vec();
                self.session.select(&ids, mode, drill_down);
                self.auto_attach_deselected_wall_items(
                    &prev,
                    env.renderer,
                    env.assets,
                    env.options,
                );
                self.switch_to_scene_tab_on_selection();
            }
            SelectionCmd::ClearSelection => {
                let prev = self.session.selection.ordered_ids().to_vec();
                self.session.selection.clear();
                self.auto_attach_deselected_wall_items(
                    &prev,
                    env.renderer,
                    env.assets,
                    env.options,
                );
            }
            SelectionCmd::FocusSelected => {
                let ids = self.session.selection.ordered_ids().to_vec();
                self.frame_objects(&ids, env.renderer, env.camera);
            }
            SelectionCmd::FocusObject(id) => {
                self.frame_objects(&[id], env.renderer, env.camera);
            }
            SelectionCmd::ToggleObjectHidden { id, hidden } => {
                let patch = single_flag_patch(id, Some(hidden), None);
                self.apply_object_flag_patches(vec![patch], "Toggle visibility", None, true, env);
            }
            SelectionCmd::SetObjectsHidden { ids, hidden } => {
                self.apply_batch_flag_cmd(scope, &ids, Some(hidden), None, true, env);
            }
            SelectionCmd::ToggleObjectLocked { id, locked } => {
                let patch = single_flag_patch(id, None, Some(locked));
                self.apply_object_flag_patches(vec![patch], "Toggle lock", None, false, env);
            }
            SelectionCmd::SetObjectsLocked { ids, locked } => {
                self.apply_batch_flag_cmd(scope, &ids, None, Some(locked), false, env);
            }
            SelectionCmd::UnhideAll => {
                let ops = build_unhide_all_ops(&self.session.document, scope);
                self.execute_flag_and_group_ops(ops, "Unhide all", None, false, env);
            }
            SelectionCmd::DeleteObjects(ids) => {
                let mut counts = (0, 0);
                if self.edit_scene(env.renderer, env.assets, env.options, |session| {
                    let (deleted, skipped, deltas) = delete_unlocked_objects(session, &ids, now_ms);
                    counts = (deleted, skipped);
                    Ok(deltas)
                }) {
                    self.show_delete_toast(counts.0, counts.1);
                }
            }
            SelectionCmd::DeleteSelected => {
                let mut counts = (0, 0);
                if self.edit_scene(env.renderer, env.assets, env.options, |session| {
                    let (deleted, skipped, deltas) = session.delete_selected(now_ms)?;
                    counts = (deleted, skipped);
                    Ok(deltas)
                }) {
                    self.show_delete_toast(counts.0, counts.1);
                }
            }
            SelectionCmd::DuplicateSelected => {
                self.edit_scene(env.renderer, env.assets, env.options, |session| {
                    session.duplicate_selected([0.25, 0., 0.25], now_ms)
                });
            }
            SelectionCmd::GroupSelected { name } => {
                let _ = self.session.group_selected(name, now_ms);
            }
            SelectionCmd::UngroupSelected => {
                let _ = self.session.ungroup_selected(now_ms);
            }
            SelectionCmd::UngroupGroup(gid) => self.ungroup_group(gid, now_ms),
            SelectionCmd::ToggleGroupCollapsed { id, collapsed } => {
                if let Some(g) = self
                    .session
                    .document
                    .scope_groups_mut(scope)
                    .iter_mut()
                    .find(|g| g.id == id)
                {
                    g.collapsed = collapsed;
                }
            }
            SelectionCmd::ToggleGroupHidden { id, hidden } => {
                self.toggle_group_hidden(id, hidden, env);
            }
            SelectionCmd::ToggleGroupLocked { id, locked } => {
                self.toggle_group_locked(id, locked, now_ms);
            }
            SelectionCmd::SetObjectsVfxDisabled { ids, vfx_disabled } => {
                self.apply_objects_vfx_disabled(ids, vfx_disabled, env);
            }
        }
    }

    fn apply_batch_flag_cmd(
        &mut self,
        scope: ZoneScope,
        ids: &[ObjectId],
        hidden: Option<bool>,
        locked: Option<bool>,
        prune_selection: bool,
        env: &mut CommandDispatchEnv<'_>,
    ) {
        let patches = build_flag_patches(&self.session.document, scope, ids, hidden, locked, None);
        if patches.is_empty() {
            return;
        }
        let label = match (hidden, locked) {
            (Some(true), _) => "Hide items",
            (Some(false), _) => "Show items",
            (_, Some(true)) => "Lock items",
            (_, Some(false)) => "Unlock items",
            (None, None) => "Update items",
        };
        self.apply_object_flag_patches(patches, label, None, prune_selection, env);
    }

    fn apply_objects_vfx_disabled(
        &mut self,
        ids: Vec<ObjectId>,
        vfx_disabled: bool,
        env: &mut CommandDispatchEnv<'_>,
    ) {
        let scope = self.session.active_scope();
        let patches = build_flag_patches(
            &self.session.document,
            scope,
            &ids,
            None,
            None,
            Some(vfx_disabled),
        );
        if !patches.is_empty() {
            let label = if vfx_disabled {
                "Disable VFX"
            } else {
                "Enable VFX"
            };
            self.apply_object_flag_patches(patches, label, None, false, env);
        }
    }

    fn apply_object_flag_patches(
        &mut self,
        entries: Vec<ObjectFlagsPatch>,
        label: &str,
        merge_key: Option<MergeKey>,
        prune_selection: bool,
        env: &mut CommandDispatchEnv<'_>,
    ) {
        let scope = self.session.active_scope();
        let mut ops = sync_group_hidden_ops(&self.session.document, scope, &entries);
        ops.insert(0, EditOp::SetEditorFlags { scope, entries });
        self.execute_flag_and_group_ops(ops, label, merge_key, prune_selection, env);
    }

    fn execute_flag_and_group_ops(
        &mut self,
        ops: Vec<EditOp>,
        label: &str,
        merge_key: Option<MergeKey>,
        prune_selection: bool,
        env: &mut CommandDispatchEnv<'_>,
    ) {
        if ops.is_empty() {
            return;
        }
        let scope = self.session.active_scope();
        let now_ms = self.now_ms();
        self.edit_scene(env.renderer, env.assets, env.options, |session| {
            let deltas = session.history.execute(
                &mut session.document,
                &session.selection,
                label,
                merge_key,
                now_ms,
                ops,
            )?;
            if prune_selection {
                session.selection.prune(&session.document, scope);
                session.history.set_last_selection_after(&session.selection);
            }
            Ok(deltas)
        });
    }

    fn ungroup_group(&mut self, gid: GroupId, now_ms: u64) {
        let scope = self.session.active_scope();
        let patches: Vec<ObjectFlagsPatch> = self
            .session
            .document
            .scope_objects(scope)
            .iter()
            .filter(|o| o.group_id == Some(gid))
            .map(|o| ObjectFlagsPatch {
                id: o.id,
                locked: None,
                hidden: None,
                vfx_disabled: None,
                label: None,
                group_id: Some(None),
            })
            .collect();
        let mut ops = Vec::new();
        if !patches.is_empty() {
            ops.push(EditOp::SetEditorFlags {
                scope,
                entries: patches,
            });
        }
        ops.push(EditOp::RemoveGroup { scope, id: gid });
        let _ = self.session.history.execute(
            &mut self.session.document,
            &self.session.selection,
            "Ungroup",
            None,
            now_ms,
            ops,
        );
    }

    fn toggle_group_hidden(
        &mut self,
        gid: GroupId,
        hidden: bool,
        env: &mut CommandDispatchEnv<'_>,
    ) {
        let scope = self.session.active_scope();
        let ops = build_toggle_group_hidden_ops(&self.session.document, scope, gid, hidden);
        self.execute_flag_and_group_ops(ops, "Toggle group visibility", None, true, env);
    }

    fn toggle_group_locked(&mut self, gid: GroupId, locked: bool, now_ms: u64) {
        let scope = self.session.active_scope();
        let Some(mut group) = self
            .session
            .document
            .scope_groups(scope)
            .iter()
            .find(|g| g.id == gid)
            .cloned()
        else {
            return;
        };
        group.locked = locked;
        let _ = self.session.history.execute(
            &mut self.session.document,
            &self.session.selection,
            "Toggle group lock",
            None,
            now_ms,
            vec![EditOp::UpsertGroup { scope, group }],
        );
    }

    fn show_delete_toast(&mut self, deleted: usize, skipped: usize) {
        let undo_key = self
            .ui_state
            .prefs
            .keybinds
            .label(crate::keybinds::ShortcutAction::Undo);
        if let Some((msg, is_warning)) =
            format_delete_toast(self.ui_state.prefs.ui_lang, &undo_key, deleted, skipped)
        {
            if is_warning {
                self.show_warning_toast(msg);
            } else {
                self.show_toast(msg);
            }
        }
    }
}

fn single_flag_patch(id: ObjectId, hidden: Option<bool>, locked: Option<bool>) -> ObjectFlagsPatch {
    ObjectFlagsPatch {
        id,
        locked,
        hidden,
        vfx_disabled: None,
        label: None,
        group_id: None,
    }
}

pub(crate) fn format_delete_toast(
    lang: UiLanguage,
    undo_key: &str,
    deleted: usize,
    skipped: usize,
) -> Option<(String, bool)> {
    if deleted > 0 {
        let deleted_str = deleted.to_string();
        let mut msg = if undo_key.is_empty() {
            lang.tf("cmd.delete_done", &[("deleted", &deleted_str)])
        } else {
            lang.tf(
                "cmd.delete_done_undo",
                &[("deleted", &deleted_str), ("undo_key", undo_key)],
            )
        };
        if skipped > 0 {
            let skipped_str = skipped.to_string();
            msg.push(' ');
            msg.push_str(&lang.tf("cmd.delete_skipped_suffix", &[("skipped", &skipped_str)]));
        }
        Some((msg, false))
    } else if skipped > 0 {
        let skipped_str = skipped.to_string();
        Some((
            lang.tf("cmd.delete_only_locked", &[("skipped", &skipped_str)]),
            true,
        ))
    } else {
        None
    }
}
