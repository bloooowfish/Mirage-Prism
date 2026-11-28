use super::{EditorRuntime, SceneRecovery};
use crate::assets::GameAssets;
use crate::editor::EditorSession;
use crate::editor::command::EditOp;
use crate::editor::delta::SceneDelta;
use crate::editor::document::Transform3D;
use crate::i18n::UiLanguage;
use crate::renderer::{RenderOptions, Renderer};
use crate::scene::ids::ObjectId;
use crate::window::recovery_state::DeviceLoss;
use anyhow::Result;
use std::time::{Duration, Instant};

pub(in crate::window) fn restoring_scene_title(lang: UiLanguage) -> &'static str {
    lang.pick(
        "Mirage Prism — 마지막 확정 씬 복구 중",
        "Mirage Prism — restoring the last confirmed scene",
        "Mirage Prism — 最後に確定したシーンを復元中",
    )
}

fn restore_confirmed_scene_toast(lang: UiLanguage, restored_immediately: bool) -> &'static str {
    if restored_immediately {
        lang.pick(
            "씬 업데이트에 실패하여 마지막 확정 씬으로 되돌렸습니다.",
            "Scene update failed; restored the last confirmed scene.",
            "シーンの更新に失敗したため、最後に確定したシーンに戻しました。",
        )
    } else {
        lang.pick(
            "씬 업데이트에 실패했습니다. 마지막 확정 씬을 복원하는 중...",
            "Scene update failed. Restoring the last confirmed scene...",
            "シーンの更新に失敗しました。最後に確定したシーンを復元中...",
        )
    }
}

impl EditorRuntime {
    pub(in crate::window) fn scene_ready(&self) -> bool {
        self.recovery.is_none()
    }

    pub(in crate::window) fn edit_scene(
        &mut self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        options: &mut RenderOptions,
        edit: impl FnOnce(&mut EditorSession) -> Result<Vec<SceneDelta>>,
    ) -> bool {
        if !self.scene_ready() {
            return false;
        }
        let mut proposed = self.session.clone();
        let deltas = match edit(&mut proposed) {
            Ok(deltas) => deltas,
            Err(error) => {
                tracing::warn!(target: "mirage_prism::editor::commands", error_kind = crate::logging::error_kind(&error), "Edit rejected");
                self.show_warning_toast(self.ui_state.ui_lang.pick(
                    "편집을 적용하지 못했습니다.",
                    "Could not apply edit.",
                    "編集を適用できませんでした。",
                ));
                return false;
            }
        };
        if let Err(error) =
            self.sync_scene_deltas(&proposed.document, renderer, assets, options, &deltas)
        {
            self.reject_scene_edit(error);
            return false;
        }
        self.session = proposed;
        true
    }

    /// A drawer or hotkey can author one field while comparison controls preview the others.
    /// Keep that live atmosphere and the authored document separate until the update succeeds.
    pub(in crate::window) fn edit_atmosphere(
        &mut self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        before: RenderOptions,
        after: RenderOptions,
        merge: bool,
    ) -> bool {
        if before.light_level == after.light_level
            && before.eorzea_hour == after.eorzea_hour
            && before.weather_id == after.weather_id
        {
            return true;
        }
        if !self.scene_ready() {
            return false;
        }
        let mut preview = self.preview;
        let mut proposed = None;
        if let Some(next) =
            preview.user_atmosphere_edit(self.session.document.atmosphere, before, after)
        {
            let mut session = self.session.clone();
            if let Err(err) = session.set_atmosphere(next, merge, self.now_ms()) {
                tracing::warn!(target: "mirage_prism::editor::commands", error_kind = crate::logging::error_kind(&err), "Atmosphere edit failed");
                self.show_warning_toast(self.ui_state.ui_lang.pick(
                    "환경 설정을 변경하지 못했습니다.",
                    "Atmosphere edit failed.",
                    "環境設定を変更できませんでした。",
                ));
                return false;
            }
            proposed = Some(session);
        }
        let authored = proposed
            .as_ref()
            .map_or(self.session.document.atmosphere, |s| s.document.atmosphere);
        let live = crate::editor::document::AtmosphereSettings {
            light_level: after.light_level,
            eorzea_hour: after.eorzea_hour,
            weather_id: Some(after.weather_id),
            enable_ssao: authored.enable_ssao && preview.allows_housing_ssao(),
        };
        if let Err(err) =
            renderer.apply_scene_deltas(assets, &[SceneDelta::UpdateAtmosphere(live)], None)
        {
            self.reject_scene_edit(err);
            return false;
        }
        renderer.take_pending_atmosphere();
        if let Some(session) = proposed {
            self.session = session;
        }
        self.preview = preview;
        true
    }

    pub(super) fn reject_scene_edit(&mut self, error: anyhow::Error) {
        if crate::renderer::live_edit::is_scene_state_uncertain(&error) {
            self.device_lost(error);
        } else {
            tracing::warn!(target: "mirage_prism::editor::commands", error_kind = crate::logging::error_kind(&error), "Scene update failed");
            self.show_warning_toast(self.ui_state.ui_lang.pick(
                "씬 업데이트에 실패했습니다.",
                "Scene update failed.",
                "シーンの更新に失敗しました。",
            ));
        }
    }

    pub(super) fn restore_confirmed_scene(
        &mut self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        error: anyhow::Error,
    ) {
        let input = self.preview.scene_input(&self.session.document, true);
        let restored_immediately = match renderer.rebuild_shell(assets, &input) {
            Ok(()) => {
                tracing::warn!(target: "mirage_prism::renderer::recovery",
                    error_kind = crate::logging::error_kind(&error), "Restored confirmed scene after edit failure");
                self.recovery = None;
                true
            }
            Err(restore) => {
                tracing::warn!(target: "mirage_prism::scene", error_kind = crate::logging::error_kind(&error),
                    "Failed to apply edited scene");
                self.schedule_recovery(&restore, Instant::now() + Duration::from_millis(500));
                false
            }
        };
        self.show_warning_toast(restore_confirmed_scene_toast(
            self.ui_state.ui_lang,
            restored_immediately,
        ));
    }

    pub(in crate::window) fn retry_scene_if_due(
        &mut self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        now: Instant,
    ) {
        let Some(SceneRecovery::Rebuild { due, started }) = self.recovery else {
            return;
        };
        if now < due {
            return;
        }
        let input = self.preview.scene_input(&self.session.document, true);
        match renderer.rebuild_shell(assets, &input) {
            Ok(()) => {
                tracing::info!(target: "mirage_prism::renderer::recovery", elapsed_ms = started.elapsed().as_millis() as u64, "Confirmed scene restored");
                self.recovery = None;
                self.show_toast(self.ui_state.ui_lang.pick(
                    "마지막 확정 씬을 복구했습니다.",
                    "Restored the last confirmed scene.",
                    "最後に確定したシーンを復元しました。",
                ));
            }
            Err(err) => {
                self.schedule_recovery(&err, now + Duration::from_secs(2));
                self.show_warning_toast(self.ui_state.ui_lang.pick(
                    "마지막 확정 씬 복원을 다시 시도하는 중...",
                    "Waiting to restore the confirmed scene...",
                    "確定済みシーンの復元を再試行しています...",
                ));
            }
        }
    }

    pub(super) fn schedule_recovery(&mut self, error: &anyhow::Error, retry: Instant) {
        let now = Instant::now();
        if crate::renderer::live_edit::is_scene_state_uncertain(error) {
            self.start_device_replacement(DeviceLoss::during("scene_rebuild"), error, now, retry);
        } else if SceneRecovery::schedule_rebuild(&mut self.recovery, now, retry) {
            tracing::warn!(target: "mirage_prism::renderer::recovery", trigger_source = "scene_rebuild",
                error_kind = crate::logging::error_kind(error), "Scheduled confirmed scene rebuild");
        }
    }

    fn start_device_replacement(
        &mut self,
        loss: DeviceLoss,
        error: &anyhow::Error,
        now: Instant,
        due: Instant,
    ) {
        if let Some(incident) = SceneRecovery::schedule_device(&mut self.recovery, loss, now, due) {
            let removed_reason = loss.removed_reason.or_else(|| {
                crate::renderer::live_edit::scene_device_removed_reason(error).map(|hr| hr.0)
            });
            tracing::warn!(target: "mirage_prism::renderer::recovery", incident_id = incident.id,
                trigger_source = incident.source, trigger_hresult = loss.trigger_hresult,
                removed_reason, error_kind = crate::logging::error_kind(error),
                "Graphics device unavailable");
        }
    }

    pub(in crate::window) fn device_lost(&mut self, error: anyhow::Error) {
        self.handle_device_loss(error, DeviceLoss::during("scene_edit"));
    }

    pub(in crate::window) fn handle_device_loss(&mut self, error: anyhow::Error, loss: DeviceLoss) {
        self.restore_gesture_checkpoint();
        let now = Instant::now();
        self.start_device_replacement(loss, &error, now, now);
        self.show_warning_toast(self.ui_state.ui_lang.pick(
            "그래픽 장치를 사용할 수 없습니다. 복구를 시도합니다.",
            "Graphics device unavailable. Attempting recovery.",
            "グラフィックスデバイスを利用できません。復元を試行します。",
        ));
    }

    pub(super) fn begin_transform(
        &mut self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        options: &mut RenderOptions,
        label: impl Into<String>,
        ids: &[ObjectId],
    ) -> bool {
        if !self.scene_ready() || self.session.history.gesture_active() {
            return false;
        }
        let mut proposed = self.session.clone();
        if proposed
            .history
            .begin_gesture(label, &proposed.selection)
            .is_err()
        {
            return false;
        }
        let begin = [SceneDelta::BeginDrag {
            scope: proposed.active_scope(),
            ids: ids.to_vec(),
        }];
        if let Err(error) =
            self.sync_scene_deltas(&proposed.document, renderer, assets, options, &begin)
        {
            self.reject_scene_edit(error);
            return false;
        }
        self.gesture_checkpoint = Some(std::mem::replace(&mut self.session, proposed));
        true
    }

    pub(super) fn preview_transform(
        &mut self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        options: &mut RenderOptions,
        entries: Vec<(ObjectId, Transform3D)>,
    ) {
        if self.gesture_checkpoint.is_none() {
            return;
        }
        let scope = self.session.active_scope();
        let ops = vec![EditOp::SetTransforms {
            scope,
            entries,
            teleport: false,
        }];
        let result = self
            .session
            .history
            .preview_gesture(&mut self.session.document, ops)
            .and_then(|deltas| {
                self.sync_scene_deltas(&self.session.document, renderer, assets, options, &deltas)
            });
        if let Err(error) = result {
            self.abandon_transform(renderer, assets, error);
        }
    }

    pub(super) fn abandon_transform(
        &mut self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        error: anyhow::Error,
    ) {
        if crate::renderer::live_edit::is_scene_state_uncertain(&error) {
            self.handle_device_loss(error, DeviceLoss::during("gesture"));
        } else {
            self.restore_gesture_checkpoint();
            self.restore_confirmed_scene(renderer, assets, error);
        }
    }

    fn restore_gesture_checkpoint(&mut self) {
        if let Some(confirmed) = self.gesture_checkpoint.take() {
            self.session = confirmed;
        }
        self.active_gizmo_drag = None;
        self.active_gesture_ids.clear();
        self.active_gesture_initial.clear();
        self.active_marquee = None;
        self.ghost_hover = None;
        self.ghost_hover_dirty = false;
        self.placement_target = None;
        self.ui_state.inspector.active_single_drag = None;
        self.ui_state.inspector.active_multi_drag = None;
        self.arbitrator
            .handle(crate::window::arbitration::ArbitrationEvent::CaptureLost);
        self.arbitrator.scene_changed();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restoring_title_and_recovery_toasts_cover_all_languages() {
        for lang in UiLanguage::ALL {
            let title = restoring_scene_title(lang);
            assert!(title.starts_with("Mirage Prism — "));
            let immediate = restore_confirmed_scene_toast(lang, true);
            let deferred = restore_confirmed_scene_toast(lang, false);
            assert!(!immediate.is_empty());
            assert!(!deferred.is_empty());
            assert_ne!(immediate, deferred);
        }
    }
}
