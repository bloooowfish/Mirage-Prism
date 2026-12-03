use super::{CommandDispatchEnv, EditorRuntime};
use crate::editor::document::PresetId;
use crate::editor::repo::{PresetRepository, RecoveryEntry, current_unix_seconds};
use crate::housing_scene::ids::ZoneScope;
use crate::ui::editor::RecoveryPromptState;

fn prompt(rec: RecoveryEntry) -> RecoveryPromptState {
    let object_count = rec.document.interior.furniture.len()
        + rec.document.scope_objects(ZoneScope::Exterior).len();
    RecoveryPromptState {
        preset_id: rec.id,
        preset_name: rec.document.meta.name,
        autosaved_at_unix: rec.autosaved_at_unix,
        object_count,
    }
}

pub(super) fn prompt_for(repo: &PresetRepository, id: &PresetId) -> Option<RecoveryPromptState> {
    match repo.hold_recovery(id) {
        Ok(offered) => offered.map(|(_, rec)| prompt(rec)),
        Err(err) => {
            tracing::warn!(target: "mirage_prism::editor::io", operation = "recovery_reserve", error_kind = crate::logging::error_kind(&err), "Could not reserve recovery");
            repo.check_recovery(id).map(prompt)
        }
    }
}

pub(super) fn pending_prompt(
    repo: &PresetRepository,
    id: &PresetId,
) -> Option<RecoveryPromptState> {
    match repo.archived_recovery(id) {
        Ok(next) => next.map(prompt),
        Err(err) => {
            crate::logging::report_input_error("recovery_open", &err);
            None
        }
    }
}

impl EditorRuntime {
    pub(super) fn report_index_warning(&mut self, just_saved: bool) -> bool {
        if self.library.repo.take_index_warning().is_none() {
            return false;
        }
        let lang = self.ui_state.prefs.ui_lang;
        let message = if just_saved {
            lang.t("recovery.index_warning_after_save")
        } else {
            lang.t("recovery.index_warning")
        };
        self.show_warning_toast(message);
        true
    }

    pub(super) fn restore_recovery(&mut self, id: &PresetId, env: &mut CommandDispatchEnv<'_>) {
        if let Err(err) = self.try_restore_recovery(id, env) {
            crate::logging::report_input_error("recovery_restore", &err);
            self.show_warning_toast(self.ui_state.prefs.ui_lang.t("recovery.restore_failed"));
        }
    }

    fn try_restore_recovery(
        &mut self,
        id: &PresetId,
        env: &mut CommandDispatchEnv<'_>,
    ) -> anyhow::Result<()> {
        if id != &self.session.document.meta.id {
            return Ok(());
        }
        self.library.autosave_worker.flush();
        let Some((held_path, rec)) = self.library.repo.hold_recovery(id)? else {
            return Ok(());
        };
        if self.switch_active_preset(rec.document, false, env) {
            // Keep a durable copy even if the next run starts before the first edit or manual save.
            self.library
                .repo
                .write_autosave(&self.session.document, current_unix_seconds())?;
            std::fs::remove_file(held_path)?;
            self.ui_state
                .set_recovery_prompt(pending_prompt(&self.library.repo, id));
        }
        Ok(())
    }
}
