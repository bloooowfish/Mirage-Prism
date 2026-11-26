use super::{EditorRuntime, SceneRecovery};
use crate::assets::GameAssets;
use crate::editor::EditorSession;
use crate::editor::command::EditOp;
use crate::editor::delta::SceneDelta;
use crate::editor::document::Transform3D;
use crate::renderer::{RenderOptions, Renderer};
use crate::scene::ids::ObjectId;
use anyhow::Result;
use std::time::{Duration, Instant};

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
                self.show_warning_toast(format!("{error:#}"));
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
                self.show_warning_toast(format!("Atmosphere edit failed: {err:#}"));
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
            self.show_warning_toast(format!("Scene update failed: {error:#}"));
        }
    }

    pub(super) fn restore_confirmed_scene(
        &mut self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        error: anyhow::Error,
    ) {
        let input = self.preview.scene_input(&self.session.document, true);
        let message = match renderer.rebuild_shell(assets, &input) {
            Ok(()) => {
                self.recovery = None;
                format!("Scene update failed: {error:#}")
            }
            Err(restore) => {
                self.schedule_recovery(&restore, Instant::now() + Duration::from_millis(500));
                format!(
                    "Scene update failed: {error:#}. Restoring the confirmed scene: {restore:#}"
                )
            }
        };
        eprintln!("[mirage-prism] {message}");
        self.show_warning_toast(message);
    }

    pub(in crate::window) fn retry_scene_if_due(
        &mut self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        now: Instant,
    ) {
        let Some(SceneRecovery::Rebuild(due)) = self.recovery else {
            return;
        };
        if now < due {
            return;
        }
        let input = self.preview.scene_input(&self.session.document, true);
        match renderer.rebuild_shell(assets, &input) {
            Ok(()) => {
                self.recovery = None;
                self.show_toast("Restored the last confirmed scene.");
            }
            Err(err) => {
                self.schedule_recovery(&err, now + Duration::from_secs(2));
                self.show_warning_toast(format!("Waiting to restore the confirmed scene: {err:#}"));
            }
        }
    }

    fn schedule_recovery(&mut self, error: &anyhow::Error, retry: Instant) {
        self.recovery = Some(
            if crate::renderer::live_edit::is_scene_state_uncertain(error) {
                SceneRecovery::ReplaceDevice(retry)
            } else {
                SceneRecovery::Rebuild(retry)
            },
        );
    }

    pub(in crate::window) fn device_lost(&mut self, error: anyhow::Error) {
        self.restore_gesture_checkpoint();
        eprintln!("[mirage-prism] graphics device unavailable: {error:#}");
        self.recovery = Some(SceneRecovery::ReplaceDevice(Instant::now()));
        self.show_warning_toast(format!("Graphics device unavailable: {error:#}"));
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
            self.device_lost(error);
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
