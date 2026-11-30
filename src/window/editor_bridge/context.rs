use super::{CommandDispatchEnv, EditorRuntime, commands};
use crate::editor::EditorSession;
use crate::editor::delta::SceneDelta;
use crate::editor::document::EstateShellConfig;
use crate::housing_scene::ids::{ExteriorSurroundings, ZoneScope};
use crate::window::drag::End;
use anyhow::Result;

impl EditorRuntime {
    /// The current document, history and pointer targets stay live while the proposed scene builds.
    pub(super) fn transition_session(
        &mut self,
        env: &mut CommandDispatchEnv<'_>,
        edit: impl FnOnce(&mut EditorSession) -> Result<Vec<SceneDelta>>,
    ) -> bool {
        let previous = self.session.document.shell.clone();
        if !self.edit_scene(env.renderer, env.assets, env.options, edit) {
            return false;
        }
        self.finish_context_change(&previous, false, env);
        true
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
        if replaced {
            self.session.selection.clear();
        } else {
            self.session.selection.prune(&self.session.document, scope);
        }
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
