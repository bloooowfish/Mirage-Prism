use super::{CommandDispatchEnv, EditorRuntime, commands};
use crate::editor::EditorSession;
use crate::editor::delta::SceneDelta;
use crate::editor::document::EstateShellConfig;
use crate::scene::ids::{ExteriorSurroundings, ZoneScope};
use crate::window::drag::End;
use anyhow::Result;

impl EditorRuntime {
    /// The current document, history and pointer targets stay live while the proposed scene builds.
    pub(super) fn transition_session(
        &mut self,
        env: &mut CommandDispatchEnv<'_>,
        edit: impl FnOnce(&mut EditorSession) -> Result<Vec<SceneDelta>>,
    ) {
        let mut proposed = self.session.clone();
        let deltas = match edit(&mut proposed) {
            Ok(deltas) => deltas,
            Err(err) => {
                self.show_warning_toast(format!("{err:#}"));
                return;
            }
        };
        if let Err(err) = self.sync_scene_deltas(
            &proposed.document,
            env.renderer,
            env.assets,
            env.options,
            &deltas,
        ) {
            self.restore_scene_after_failed_preset(env, err);
            return;
        }
        let previous = self.session.document.shell.clone();
        self.session = proposed;
        self.finish_context_change(&previous, false, env);
    }

    pub(super) fn finish_context_change(
        &mut self,
        previous: &EstateShellConfig,
        replaced: bool,
        env: &mut CommandDispatchEnv<'_>,
    ) {
        let next = &self.session.document.shell;
        if !replaced && previous == next {
            return;
        }
        let (scope, size, district) = (next.active_scope, next.size, next.district);
        self.arbitrator.scene_changed();
        if env.drag.active()
            && self.arbitrator.state()
                != crate::window::arbitration::InteractionState::UiPointerActive
        {
            env.drag.end(env.hwnd, End::Cancelled);
        }
        self.session.selection.clear();
        self.active_gizmo_drag = None;
        self.active_gesture_ids.clear();
        self.active_gesture_initial.clear();
        self.active_marquee = None;
        self.hovered_owner = None;
        self.hovered_gizmo_handle = None;
        self.last_click_hits.clear();
        self.last_click_shell_hit = None;
        self.ghost_hover = None;
        self.ghost_hover_dirty = false;
        self.ghost_elev_y = 0.0;
        self.placement_target = None;
        self.cached_validation_key = None;
        self.cached_validation = Default::default();
        self.ui_state.clear_scene_targets();
        self.moved_ids_pending_wall_attach.clear();
        self.refresh_designs();
        if scope == ZoneScope::Exterior {
            self.ensure_ward_plots_cached(district, env.assets);
            if let Some(ExteriorSurroundings::Ward { district, .. }) = self
                .session
                .document
                .exterior
                .as_ref()
                .map(|e| e.surroundings)
            {
                self.ensure_ward_plots_cached(district, env.assets);
            }
        }
        if previous.active_scope != scope || previous.size != size {
            commands::reposition_camera_for_scope(env.camera, scope, size);
        }
    }
}
