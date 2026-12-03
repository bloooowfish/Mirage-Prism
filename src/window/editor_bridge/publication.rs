use super::{EditorRuntime, SceneRecovery};
use crate::assets::GameAssets;
use crate::editor::EditorSession;
use crate::editor::command::EditOp;
use crate::editor::delta::SceneDelta;
use crate::editor::document::{PresetDocument, Transform3D};
use crate::housing_live::HousingLiveRuntime;
use crate::housing_scene::ids::ObjectId;
use crate::i18n::UiLanguage;
use crate::renderer::{RenderOptions, Renderer};
use crate::window::recovery_state::DeviceLoss;
use anyhow::Result;
use std::time::{Duration, Instant};

fn sync_live_deltas(
    live: &mut HousingLiveRuntime,
    preview: &crate::launch::PreviewOverrides,
    document: &PresetDocument,
    renderer: &mut Renderer,
    assets: &mut GameAssets,
    options: &mut RenderOptions,
    deltas: &[SceneDelta],
) -> Result<()> {
    if deltas.is_empty() {
        return Ok(());
    }
    let needs_rebuild = deltas
        .iter()
        .any(|d| matches!(d, SceneDelta::RebuildShell { .. }));
    let rebuild_input = needs_rebuild.then(|| preview.scene_input(document, true));
    let deltas = preview.live_deltas(
        deltas,
        document.shell.size.is_single_room(),
        renderer.weather_catalog(),
        renderer.default_weather_id(),
    );
    live.apply_scene_deltas(renderer, assets, &deltas, rebuild_input.as_ref())?;
    let pending = live.take_pending_atmosphere();
    if needs_rebuild {
        options.atmosphere.is_indoor = renderer.is_indoor_housing();
        preview.apply_atmosphere(
            document.atmosphere,
            renderer.weather_catalog(),
            renderer.default_weather_id(),
            options,
        );
    } else if let Some(atmo) = pending {
        options.atmosphere.light_level = atmo.light_level;
        options.postfx.enable_housing_ssao = atmo.enable_ssao;
        options.atmosphere.eorzea_hour = atmo.eorzea_hour;
        options.atmosphere.weather_id = atmo.weather_id.unwrap_or(renderer.default_weather_id());
    }
    Ok(())
}

pub(in crate::window) fn restoring_scene_title(lang: UiLanguage) -> &'static str {
    lang.t("publish.restoring_scene_title")
}

fn restore_confirmed_scene_toast(lang: UiLanguage, restored_immediately: bool) -> &'static str {
    if restored_immediately {
        lang.t("publish.scene_update_failed_restored")
    } else {
        lang.t("publish.scene_update_failed_restoring")
    }
}

impl EditorRuntime {
    pub(super) fn sync_scene_deltas(
        &mut self,
        document: &PresetDocument,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        options: &mut RenderOptions,
        deltas: &[SceneDelta],
    ) -> Result<()> {
        sync_live_deltas(
            &mut self.live,
            &self.preview,
            document,
            renderer,
            assets,
            options,
            deltas,
        )
    }

    pub(super) fn sync_session_deltas(
        &mut self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        options: &mut RenderOptions,
        deltas: &[SceneDelta],
    ) -> Result<()> {
        sync_live_deltas(
            &mut self.live,
            &self.preview,
            &self.session.document,
            renderer,
            assets,
            options,
            deltas,
        )
    }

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
                self.show_warning_toast(self.ui_state.prefs.ui_lang.t("publish.edit_apply_failed"));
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
        if before.atmosphere.light_level == after.atmosphere.light_level
            && before.atmosphere.eorzea_hour == after.atmosphere.eorzea_hour
            && before.atmosphere.weather_id == after.atmosphere.weather_id
        {
            return true;
        }
        if !self.scene_ready() {
            return false;
        }
        let mut preview = self.preview;
        let next = preview.user_atmosphere_edit(self.session.document.atmosphere, before, after);
        if next.is_some() && self.session.history.gesture_active() {
            tracing::warn!(target: "mirage_prism::editor::commands", "Atmosphere edit rejected during active gesture");
            self.show_warning_toast(
                self.ui_state
                    .prefs
                    .ui_lang
                    .t("publish.atmosphere_edit_failed"),
            );
            return false;
        }
        let authored = next.unwrap_or(self.session.document.atmosphere);
        let live = crate::editor::document::AtmosphereSettings {
            light_level: after.atmosphere.light_level,
            eorzea_hour: after.atmosphere.eorzea_hour,
            weather_id: Some(after.atmosphere.weather_id),
            enable_ssao: authored.enable_ssao && preview.allows_housing_ssao(),
        };
        if let Err(err) = self.live.apply_scene_deltas(
            renderer,
            assets,
            &[SceneDelta::UpdateAtmosphere(live)],
            None,
        ) {
            self.reject_scene_edit(err);
            return false;
        }
        self.live.take_pending_atmosphere();
        if let Some(next_atmo) = next
            && let Err(err) = self.session.set_atmosphere(next_atmo, merge, self.now_ms())
        {
            tracing::warn!(target: "mirage_prism::editor::commands", error_kind = crate::logging::error_kind(&err), "Atmosphere edit failed");
            self.show_warning_toast(
                self.ui_state
                    .prefs
                    .ui_lang
                    .t("publish.atmosphere_edit_failed"),
            );
            return false;
        }
        self.preview = preview;
        true
    }

    pub(super) fn reject_scene_edit(&mut self, error: anyhow::Error) {
        if crate::renderer::dynamic_scene::is_scene_state_uncertain(crate::logging::original_error(
            &error,
        )) {
            self.device_lost(error);
        } else {
            tracing::warn!(target: "mirage_prism::editor::commands", error_kind = crate::logging::error_kind(&error), "Scene update failed");
            self.show_warning_toast(self.ui_state.prefs.ui_lang.t("publish.scene_update_failed"));
        }
    }

    pub(super) fn restore_confirmed_scene(
        &mut self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        error: anyhow::Error,
    ) {
        let input = self.preview.scene_input(&self.session.document, true);
        let restored_immediately = match self.live.rebuild_shell(renderer, assets, &input) {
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
            self.ui_state.prefs.ui_lang,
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
        match self.live.rebuild_shell(renderer, assets, &input) {
            Ok(()) => {
                tracing::info!(target: "mirage_prism::renderer::recovery", elapsed_ms = started.elapsed().as_millis() as u64, "Confirmed scene restored");
                self.recovery = None;
                self.show_toast(
                    self.ui_state
                        .prefs
                        .ui_lang
                        .t("publish.confirmed_scene_restored"),
                );
            }
            Err(err) => {
                self.schedule_recovery(&err, now + Duration::from_secs(2));
                self.show_warning_toast(
                    self.ui_state
                        .prefs
                        .ui_lang
                        .t("publish.confirmed_scene_retrying"),
                );
            }
        }
    }

    pub(super) fn schedule_recovery(&mut self, error: &anyhow::Error, retry: Instant) {
        let now = Instant::now();
        if crate::renderer::dynamic_scene::is_scene_state_uncertain(crate::logging::original_error(
            error,
        )) {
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
                crate::renderer::dynamic_scene::scene_device_removed_reason(
                    crate::logging::original_error(error),
                )
                .map(|hr| hr.0)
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
        self.show_warning_toast(
            self.ui_state
                .prefs
                .ui_lang
                .t("publish.device_unavailable_recovering"),
        );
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
        if self
            .session
            .history
            .begin_gesture(label, &self.session.selection)
            .is_err()
        {
            return false;
        }
        let begin = [SceneDelta::BeginDrag {
            scope: self.session.active_scope(),
            ids: ids.to_vec(),
        }];
        if let Err(error) = self.sync_session_deltas(renderer, assets, options, &begin) {
            let _ = self
                .session
                .history
                .cancel_gesture(&mut self.session.document, &mut self.session.selection);
            self.reject_scene_edit(error);
            return false;
        }
        true
    }

    pub(super) fn preview_transform(
        &mut self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        options: &mut RenderOptions,
        entries: Vec<(ObjectId, Transform3D)>,
    ) {
        if !self.session.history.gesture_active() {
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
            .and_then(|deltas| self.sync_session_deltas(renderer, assets, options, &deltas));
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
        if crate::renderer::dynamic_scene::is_scene_state_uncertain(crate::logging::original_error(
            &error,
        )) {
            self.handle_device_loss(error, DeviceLoss::during("gesture"));
        } else {
            self.restore_gesture_checkpoint();
            self.restore_confirmed_scene(renderer, assets, error);
        }
    }

    fn restore_gesture_checkpoint(&mut self) {
        let _ = self
            .session
            .history
            .cancel_gesture(&mut self.session.document, &mut self.session.selection);
        self.viewport.active_gizmo_drag = None;
        self.viewport.active_gesture_ids.clear();
        self.viewport.active_gesture_initial.clear();
        self.viewport.active_marquee = None;
        self.viewport.ghost_hover = None;
        self.viewport.ghost_hover_dirty = false;
        self.viewport.placement_target = None;
        self.ui_state.inspector.active_single_drag = None;
        self.ui_state.inspector.active_multi_drag = None;
        self.viewport
            .arbitrator
            .handle(crate::window::arbitration::ArbitrationEvent::CaptureLost);
        self.viewport.arbitrator.scene_changed();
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
