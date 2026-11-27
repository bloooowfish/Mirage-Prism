use super::*;
use crate::editor::document::PresetId;
use crate::editor::repo::RecoveryEntry;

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
            eprintln!(
                "[mirage-prism] unable to reserve recovery {}: {err:#}",
                id.as_str()
            );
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
            eprintln!("[mirage-prism] unable to open pending recovery: {err:#}");
            None
        }
    }
}

impl EditorRuntime {
    pub(super) fn report_index_warning(&mut self, just_saved: bool) -> bool {
        let Some(error) = self.repo.take_index_warning() else {
            return false;
        };
        let lang = self.ui_state.ui_lang;
        let message = if just_saved {
            lang.pick(
                "프리셋을 저장했지만 목록 색인을 갱신하지 못했습니다",
                "Preset saved, but its list index could not be updated",
                "プリセットは保存されましたが、一覧の更新に失敗しました",
            )
        } else {
            lang.pick(
                "프리셋 목록 색인을 갱신하지 못했습니다",
                "Could not update the preset list index",
                "プリセット一覧の更新に失敗しました",
            )
        };
        eprintln!("[mirage-prism] preset index warning: {error}");
        self.show_warning_toast(message);
        true
    }

    pub(super) fn restore_recovery(&mut self, id: &PresetId, env: &mut CommandDispatchEnv<'_>) {
        if let Err(err) = self.try_restore_recovery(id, env) {
            eprintln!("[mirage-prism] restore recovery failed: {err:#}");
            self.show_warning_toast(self.ui_state.ui_lang.pick(
                "복구본을 불러오지 못했습니다.",
                "Failed to restore recovery.",
                "復旧データを読み込めませんでした。",
            ));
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
        let Some((held_path, rec)) = self.repo.hold_recovery(id)? else {
            return Ok(());
        };
        if self.switch_active_preset(rec.document, false, env) {
            // Keep a durable copy even if the next run starts before the first edit or manual save.
            self.repo
                .write_autosave(&self.session.document, current_unix_seconds())?;
            std::fs::remove_file(held_path)?;
            self.ui_state
                .set_recovery_prompt(pending_prompt(&self.repo, id));
        }
        Ok(())
    }
}
