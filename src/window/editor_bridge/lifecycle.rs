use glam::Vec3;
use windows::Win32::Foundation::HWND;

use super::super::autosave::ManualSaveJob;
use super::{
    CommandDispatchEnv, EditorRuntime, ViewportEnv, format_missing_items_note,
    prepare_preset_for_switch, recovery,
};
use crate::assets::GameAssets;
use crate::assets::pcb::PCB_MAT_WALL;
use crate::catalog::types::PlacementCategory;
use crate::editor::clipboard::{build_clipboard_payload, decode_clipboard_json};
use crate::editor::command::EditOp;
use crate::editor::document::{PresetDocument, PresetSource, Transform3D};
use crate::editor::picking::PickRay;
use crate::editor::repo::current_unix_seconds;
use crate::editor::transforms::{WALL_AUTO_ATTACH_MAX_DIST, compute_nearby_wall_snap};
use crate::editor::{BudgetStatus, EditorSession};
use crate::housing_scene::ids::{ObjectId, SceneOwner, ZoneScope};
use crate::i18n::UiLanguage;
use crate::renderer::camera::Camera;
use crate::renderer::{RenderOptions, Renderer};
use crate::ui::UiOverlay;
use crate::ui::editor::{PendingUnsavedAction, RightDockTab};
use crate::window::arbitration::{ArbitrationEvent, WorkspaceMode};
use crate::window::clipboard;
use crate::window::drag::{DragState, End};

impl EditorRuntime {
    pub(in crate::window) fn set_workspace_mode(
        &mut self,
        next: WorkspaceMode,
        ctx: &mut ViewportEnv<'_>,
    ) {
        self.handle_arbitration_event(ArbitrationEvent::SetMode(next), None, None, ctx);
        ctx.ui.visible = true;
        if next == WorkspaceMode::View {
            if ctx.ui.cancel_input(false) {
                self.cancel_inspector_drag(ctx.renderer, ctx.assets, ctx.options);
            }
            self.viewport.hovered_owner = None;
            self.viewport.hovered_gizmo_handle = None;
            self.viewport.active_marquee = None;
            self.viewport.ghost_hover = None;
            self.viewport.ghost_hover_dirty = false;
            self.viewport.idle_hover_dirty = false;
            self.viewport.placement_target = None;
            let lang = self.ui_state.prefs.ui_lang;
            let ui_key = self
                .ui_state
                .prefs
                .keybinds
                .label(crate::keybinds::ShortcutAction::ToggleUiMode);
            let msg = if ui_key.is_empty() {
                lang.t("bridge.hud_hidden_esc").to_owned()
            } else {
                lang.tf("bridge.hud_hidden_key_or_esc", &[("key", &ui_key)])
            };
            self.show_toast(msg);
        } else {
            self.toasts.clear();
        }
    }

    pub(in crate::window) fn prompt_exit_app(&mut self) {
        self.flush_pending_preset_io();
        if self.session.is_dirty() {
            self.ui_state.prompt_unsaved(PendingUnsavedAction::CloseApp);
        } else {
            self.ui_state.modals.quit_confirm_open = true;
        }
    }

    pub(in crate::window) fn request_close_or_quit(
        &mut self,
        ui: &mut UiOverlay,
        quit: &mut bool,
        hwnd: HWND,
        drag: &DragState,
    ) {
        self.flush_pending_preset_io();
        if !self.session.is_dirty() {
            *quit = true;
            return;
        }
        if self.viewport.arbitrator.mode() == WorkspaceMode::View {
            let _ = self
                .viewport
                .arbitrator
                .handle(ArbitrationEvent::SetMode(WorkspaceMode::Edit));
            drag.end(hwnd, End::Cancelled);
            ui.visible = true;
        }
        self.ui_state.prompt_unsaved(PendingUnsavedAction::CloseApp);
    }

    pub(super) fn switch_to_scene_tab_on_selection(&mut self) {
        if !self.session.selection.is_empty()
            && self.ui_state.dock.right_tab == RightDockTab::Atmosphere
        {
            self.ui_state.dock.right_tab = RightDockTab::Scene;
            self.ui_state.dock.right_dock_open = true;
        }
    }

    fn snap_single_wall_item(
        &mut self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        options: &RenderOptions,
        id: ObjectId,
    ) -> Option<Transform3D> {
        let catalog = self.assets.catalog.as_ref()?;
        let (obj_pos, obj_rot, obj_catalog_id) = self
            .session
            .document
            .scope_objects(ZoneScope::Interior)
            .iter()
            .find(|o| o.id == id && !o.locked && o.group_id.is_none())
            .map(|o| (o.transform.pos, o.transform.rotation_rad, o.catalog_id))?;
        let is_wall = catalog
            .furniture_by_catalog(ZoneScope::Interior, obj_catalog_id)
            .is_some_and(|e| e.category == PlacementCategory::WallMounted);
        if !is_wall {
            return None;
        }
        let exclude = [SceneOwner::Placed(id)];
        let pos = Vec3::from_array(obj_pos);
        let search_pad = Vec3::splat(WALL_AUTO_ATTACH_MAX_DIST + 0.5);
        let snapped = self.live.with_nearby_front_face_candidates(
            renderer,
            assets,
            pos - search_pad,
            pos + search_pad,
            options.scene.show_furniture,
            |shell_collision, candidates, meshes| {
                compute_nearby_wall_snap(pos, obj_rot, WALL_AUTO_ATTACH_MAX_DIST, |origin, dir| {
                    let shell_hit = shell_collision
                        .raycast_front_face(origin, dir, WALL_AUTO_ATTACH_MAX_DIST, PCB_MAT_WALL)
                        .map(|h| (h.point, h.normal, h.distance));
                    let mesh_hit = crate::editor::picking::surface_raycast_front_face(
                        &PickRay { origin, dir },
                        candidates,
                        meshes,
                        &exclude,
                    )
                    .filter(|h| h.t <= WALL_AUTO_ATTACH_MAX_DIST && h.world_normal.y.abs() < 0.25)
                    .map(|h| (h.world_pos, h.world_normal, h.t));
                    match (shell_hit, mesh_hit) {
                        (Some(a), Some(b)) => Some(if a.2 <= b.2 { a } else { b }),
                        (Some(a), None) => Some(a),
                        (None, Some(b)) => Some(b),
                        (None, None) => None,
                    }
                })
            },
        )?;
        (!self
            .check_object_shell_collision(ZoneScope::Interior, obj_catalog_id, snapped)
            .is_colliding())
        .then_some(snapped)
    }

    pub(super) fn auto_attach_deselected_wall_items(
        &mut self,
        prev_selected: &[ObjectId],
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        options: &mut RenderOptions,
    ) {
        if !self.view_flags.auto_attach_wall_mounted
            || self.session.active_scope() != ZoneScope::Interior
            || prev_selected.is_empty()
        {
            return;
        }
        // Keep relative layout of multi-item selections intact instead of re-snapping members to walls.
        if prev_selected.len() > 1 {
            for &id in prev_selected {
                if !self.session.selection.contains(id) {
                    self.viewport.moved_ids_pending_wall_attach.remove(&id);
                }
            }
            return;
        }
        if self.assets.catalog.is_none() {
            return;
        }
        let mut entries = Vec::new();
        let mut processed = Vec::new();
        for &id in prev_selected {
            if self.session.selection.contains(id)
                || !self.viewport.moved_ids_pending_wall_attach.contains(&id)
            {
                continue;
            }
            processed.push(id);
            if let Some(next_tf) = self.snap_single_wall_item(renderer, assets, options, id) {
                entries.push((id, next_tf));
            }
        }
        if !entries.is_empty() {
            let now = self.now_ms();
            if !self.edit_scene(renderer, assets, options, |session| {
                session.history.execute(
                    &mut session.document,
                    &session.selection,
                    "Auto-attach to wall",
                    None,
                    now,
                    vec![EditOp::SetTransforms {
                        scope: ZoneScope::Interior,
                        entries,
                        teleport: false,
                    }],
                )
            }) {
                return;
            }
        }
        for id in processed {
            self.viewport.moved_ids_pending_wall_attach.remove(&id);
        }
    }

    fn preserve_recovery_before_save(&mut self, lang: UiLanguage) -> bool {
        if self.ui_state.modals.recovery_prompt.is_some()
            && let Err(err) = self
                .library
                .repo
                .hold_recovery(&self.session.document.meta.id)
        {
            tracing::warn!(target: "mirage_prism::editor::io", error_kind = crate::logging::error_kind(&err), "Failed to preserve recovery before saving");
            self.show_warning_toast(lang.t("bridge.save_cancelled_recovery_preserve"));
            return false;
        }
        true
    }

    fn show_manual_save_success_toast(&mut self, lang: UiLanguage) {
        if self.report_index_warning(true) {
            return;
        }
        let name = self.session.document.meta.name.clone();
        let interior = self.session.budget_status(ZoneScope::Interior);
        let exterior = self.session.budget_status(ZoneScope::Exterior);
        let (msg, is_warning) = format_save_toast(lang, false, &name, interior, exterior);
        if is_warning {
            self.show_warning_toast(msg);
        } else {
            self.show_toast(msg);
        }
    }

    pub(in crate::window) fn poll_manual_save_result(&mut self) -> bool {
        let Some(outcome) = self.library.autosave_worker.poll_manual_result() else {
            return false;
        };
        let lang = self.ui_state.prefs.ui_lang;
        match outcome.result {
            Ok(completed) => {
                let meta = self.library.repo.apply_completed_manual_save(completed);
                if self.session.document.meta.id == outcome.preset_id {
                    self.session.document.meta = meta;
                    self.session.mark_saved_at_revision(outcome.saved_rev);
                    if self.session.history.current_revision() == outcome.saved_rev {
                        self.library.autosave.reset(outcome.saved_rev);
                    }
                }
                self.show_manual_save_success_toast(lang);
            }
            Err(err_msg) => {
                self.show_warning_toast(lang.tf("bridge.save_failed", &[("error", &err_msg)]));
            }
        }
        true
    }

    pub(in crate::window) fn flush_pending_preset_io(&mut self) {
        self.library.autosave_worker.flush();
        self.poll_manual_save_result();
    }

    pub(in crate::window) fn save_active_preset(&mut self) {
        self.poll_manual_save_result();
        let lang = self.ui_state.prefs.ui_lang;
        if !self.preserve_recovery_before_save(lang) {
            return;
        }
        let saved_rev = self.session.history.current_revision();
        let snapshot = if self.session.history.gesture_active() {
            match self
                .session
                .history
                .confirmed_document_snapshot(&self.session.document)
            {
                Ok(snap) => snap.into_owned(),
                Err(err) => {
                    tracing::warn!(target: "mirage_prism::editor::io", error_kind = crate::logging::error_kind(&err), "Preset save failed");
                    self.show_warning_toast(
                        lang.tf("bridge.save_failed", &[("error", &err.to_string())]),
                    );
                    return;
                }
            }
        } else {
            self.session.document.clone()
        };
        match self.library.repo.prepare_manual_save(
            snapshot,
            self.assets.catalog.clone(),
            current_unix_seconds(),
        ) {
            Ok(prepared) => self.library.autosave_worker.enqueue_manual(ManualSaveJob {
                prepared,
                saved_rev,
            }),
            Err(err) => {
                tracing::warn!(target: "mirage_prism::editor::io", error_kind = crate::logging::error_kind(&err), "Preset save failed");
                self.show_warning_toast(
                    lang.tf("bridge.save_failed", &[("error", &err.to_string())]),
                );
            }
        }
    }

    pub(in crate::window) fn save_active_preset_sync(&mut self) {
        let lang = self.ui_state.prefs.ui_lang;
        self.flush_pending_preset_io();
        if !self.preserve_recovery_before_save(lang) {
            return;
        }
        let now_unix = current_unix_seconds();
        let save_result = if self.session.history.gesture_active() {
            match self
                .session
                .history
                .confirmed_document_snapshot(&self.session.document)
            {
                // Owned save: the snapshot is cloned once by `into_owned`, not again inside the repo.
                Ok(snap) => self
                    .library
                    .repo
                    .save_owned_with_catalog(
                        snap.into_owned(),
                        self.assets.catalog.as_deref(),
                        now_unix,
                    )
                    .map(|(saved, _)| {
                        self.session.document.meta = saved.meta;
                        self.session.mark_saved();
                    }),
                Err(err) => Err(err),
            }
        } else {
            self.library
                .repo
                .save_with_catalog(
                    &mut self.session.document,
                    self.assets.catalog.as_deref(),
                    now_unix,
                )
                .map(|_| {
                    self.session.mark_saved();
                })
        };
        match save_result {
            Ok(()) => {
                self.library
                    .autosave
                    .reset(self.session.history.current_revision());
                self.show_manual_save_success_toast(lang);
            }
            Err(err) => {
                tracing::warn!(target: "mirage_prism::editor::io", error_kind = crate::logging::error_kind(&err), "Preset save failed");
                self.show_warning_toast(
                    lang.tf("bridge.save_failed", &[("error", &err.to_string())]),
                );
            }
        }
    }

    pub(super) fn switch_active_preset(
        &mut self,
        doc: PresetDocument,
        mark_clean: bool,
        env: &mut CommandDispatchEnv<'_>,
    ) -> bool {
        self.activate_preset(doc, mark_clean, None, env)
    }

    pub(super) fn activate_preset(
        &mut self,
        mut doc: PresetDocument,
        mark_clean: bool,
        import_at: Option<u64>,
        env: &mut CommandDispatchEnv<'_>,
    ) -> bool {
        if !self.scene_ready() || self.session.history.gesture_active() {
            return false;
        }
        self.flush_pending_preset_io();
        self.library.pending_preset = None;
        let prev_scope = self.session.active_scope();
        let previous = self.session.document.shell.clone();
        let original_scope = doc.shell.active_scope;
        prepare_preset_for_switch(prev_scope, &mut doc, self.assets.catalog.as_deref());
        let next_scope = doc.shell.active_scope;
        let input = self.preview.scene_input(&doc, true);
        if let Err(err) = self.live.rebuild_shell(env.renderer, env.assets, &input) {
            self.reject_scene_edit(err);
            return false;
        }
        if let Some(now) = import_at {
            doc.shell.active_scope = original_scope;
            if let Err(err) =
                self.library
                    .repo
                    .commit_import(&mut doc, self.assets.catalog.as_deref(), now)
            {
                self.restore_scene_after_failed_preset(env, err);
                return false;
            }
            doc.shell.active_scope = next_scope;
        }
        env.options.atmosphere.is_indoor = env.renderer.is_indoor_housing();
        self.preview.apply_atmosphere(
            doc.atmosphere,
            env.renderer.weather_catalog(),
            env.renderer.default_weather_id(),
            env.options,
        );
        let recovery = if mark_clean {
            recovery::prompt_for(&self.library.repo, &doc.meta.id)
        } else {
            None
        };
        let is_external =
            doc.meta.source == Some(PresetSource::ImportedFile) || import_at.is_some();
        let name = doc.meta.name.clone();
        self.session = if mark_clean {
            EditorSession::new(doc)
        } else {
            EditorSession::from_recovery(doc)
        };
        self.library
            .autosave
            .reset(self.session.history.current_revision());
        self.finish_context_change(&previous, true, env);
        self.refresh_validation();
        let missing_count = self
            .session
            .document
            .interior
            .furniture
            .iter()
            .filter(|obj| {
                self.live
                    .housing_assets()
                    .housing_item_id(ZoneScope::Interior, obj.catalog_id)
                    .is_none()
            })
            .count()
            + self.session.document.exterior.as_ref().map_or(0, |ext| {
                ext.furniture
                    .iter()
                    .filter(|obj| {
                        self.live
                            .housing_assets()
                            .housing_item_id(ZoneScope::Exterior, obj.catalog_id)
                            .is_none()
                    })
                    .count()
            });
        self.ui_state.set_recovery_prompt(recovery);
        if self.cached_validation.has_errors() {
            let count = self.cached_validation.summary_violation_count();
            let mut msg = format_opened_with_violations_toast(
                self.ui_state.prefs.ui_lang,
                &name,
                count,
                is_external,
            );
            if missing_count > 0 {
                msg.push_str(&format_missing_items_note(
                    self.ui_state.prefs.ui_lang,
                    missing_count,
                ));
            }
            self.show_warning_toast(msg);
        } else if missing_count > 0 {
            let mut msg = self
                .ui_state
                .prefs
                .ui_lang
                .tf("bridge.preset_opened", &[("name", &name)]);
            msg.push_str(&format_missing_items_note(
                self.ui_state.prefs.ui_lang,
                missing_count,
            ));
            self.show_warning_toast(msg);
        } else {
            self.show_toast(
                self.ui_state
                    .prefs
                    .ui_lang
                    .tf("bridge.preset_opened", &[("name", &name)]),
            );
        }
        true
    }

    pub(super) fn restore_scene_after_failed_preset(
        &mut self,
        env: &mut CommandDispatchEnv<'_>,
        error: anyhow::Error,
    ) {
        self.restore_confirmed_scene(env.renderer, env.assets, error);
    }

    pub(in crate::window) fn copy_selected_to_clipboard(&mut self, hwnd: HWND) {
        let scope = self.session.active_scope();
        let Some(payload) = build_clipboard_payload(
            &self.session.document,
            scope,
            self.session.selection.ordered_ids(),
        ) else {
            return;
        };
        let lang = self.ui_state.prefs.ui_lang;
        match serde_json::to_string(&payload) {
            Ok(json) => match clipboard::copy_text(hwnd, &json) {
                Ok(()) => {
                    let count = payload.objects.len().to_string();
                    let msg = lang.tf("bridge.clipboard_copied", &[("count", &count)]);
                    self.show_toast(msg);
                }
                Err(err) => {
                    crate::logging::report_input_error("clipboard_copy", &err);
                    self.show_warning_toast(lang.t("bridge.clipboard_copy_failed"));
                }
            },
            Err(err) => {
                crate::logging::report_input_error("clipboard_encode", &anyhow::Error::from(err));
                self.show_warning_toast(lang.t("bridge.clipboard_copy_failed"));
            }
        }
    }

    pub(in crate::window) fn paste_from_clipboard(
        &mut self,
        hwnd: HWND,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        options: &mut RenderOptions,
    ) {
        let lang = self.ui_state.prefs.ui_lang;
        let text = match clipboard::read_text(hwnd) {
            Ok(Some(text)) => text,
            Ok(None) => {
                self.show_warning_toast(lang.t("bridge.clipboard_paste_empty"));
                return;
            }
            Err(err) => {
                crate::logging::report_input_error("clipboard_read", &err);
                self.show_warning_toast(lang.t("bridge.clipboard_paste_failed"));
                return;
            }
        };
        let payload = match decode_clipboard_json(&text) {
            Ok(payload) => payload,
            Err(err) => {
                crate::logging::report_input_error("clipboard_decode", &err);
                self.show_warning_toast(lang.t("bridge.clipboard_paste_empty"));
                return;
            }
        };
        if let Err(err) = payload.objects.iter().try_for_each(|obj| {
            self.validate_placement_row(payload.source_scope, obj.catalog_id, obj.item_id)
        }) {
            crate::logging::report_input_error("clipboard_paste", &err);
            self.show_warning_toast(
                self.ui_state
                    .prefs
                    .ui_lang
                    .t("bridge.clipboard_paste_invalid"),
            );
            return;
        }
        let now_ms = self.now_ms();
        let lang = self.ui_state.prefs.ui_lang;
        if self.edit_scene(renderer, assets, options, |session| {
            session.paste_payload(&payload, [0.25, 0.0, 0.25], now_ms)
        }) {
            let count = payload.objects.len().to_string();
            let msg = lang.tf("bridge.clipboard_pasted", &[("count", &count)]);
            self.show_toast(msg);
        }
    }

    pub(in crate::window) fn frame_objects(
        &mut self,
        ids: &[ObjectId],
        renderer: &Renderer,
        camera: &mut Camera,
    ) {
        if ids.is_empty() {
            return;
        }
        let scope = self.session.active_scope();
        let mut bmin = Vec3::splat(f32::INFINITY);
        let mut bmax = Vec3::splat(f32::NEG_INFINITY);
        let mut found = false;
        for &id in ids {
            if let Some((mn, mx)) = renderer.owner_world_aabb(SceneOwner::Placed(id).to_owner_tag())
            {
                bmin = bmin.min(mn);
                bmax = bmax.max(mx);
                found = true;
            } else if let Some(obj) = self
                .session
                .document
                .scope_objects(scope)
                .iter()
                .find(|o| o.id == id)
            {
                let p = Vec3::from_array(obj.transform.pos);
                bmin = bmin.min(p - Vec3::splat(0.5));
                bmax = bmax.max(p + Vec3::splat(0.5));
                found = true;
            }
        }
        if !found {
            return;
        }
        let center = 0.5 * (bmin + bmax);
        let radius = (0.5 * (bmax - bmin)).length().max(0.6);
        let half_sin = (camera.fov_y_rad * 0.5).sin().max(0.2);
        let dist = (radius / half_sin * 1.35).clamp(1.2, 40.0);
        camera.pos = center - camera.forward() * dist;
        self.viewport.arbitrator.note_camera_moved();
    }
}

pub(crate) fn format_opened_with_violations_toast(
    lang: UiLanguage,
    name: &str,
    count: usize,
    is_external: bool,
) -> String {
    let count = count.to_string();
    let key = if is_external {
        "bridge.opened_external_violations"
    } else {
        "bridge.opened_violations"
    };
    lang.tf(key, &[("name", name), ("count", &count)])
}

pub(crate) fn format_save_toast(
    lang: UiLanguage,
    is_save_as: bool,
    name: &str,
    interior: BudgetStatus,
    exterior: BudgetStatus,
) -> (String, bool) {
    let base_key = if is_save_as {
        "bridge.saved_as"
    } else {
        "bridge.saved"
    };
    let base = lang.tf(base_key, &[("name", name)]);
    let mut parts: Vec<String> = Vec::new();
    if interior.over_limit {
        let used = interior.used.to_string();
        let limit = interior.limit.to_string();
        parts.push(lang.tf(
            "bridge.budget_interior_usage",
            &[("used", &used), ("limit", &limit)],
        ));
    }
    if exterior.over_limit {
        let used = exterior.used.to_string();
        let limit = exterior.limit.to_string();
        parts.push(lang.tf(
            "bridge.budget_exterior_usage",
            &[("used", &used), ("limit", &limit)],
        ));
    }
    if parts.is_empty() {
        (base, false)
    } else {
        let joined = parts.join(", ");
        (
            lang.tf(
                "bridge.saved_over_limit_warning",
                &[("base", &base), ("details", &joined)],
            ),
            true,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_opened_with_violations_toast_covers_external_and_saved_across_languages() {
        for lang in UiLanguage::ALL {
            let ext_msg = format_opened_with_violations_toast(lang, "RMP", 3, true);
            let saved_msg = format_opened_with_violations_toast(lang, "Saved", 2, false);
            assert!(ext_msg.contains("RMP") && ext_msg.contains('3'));
            assert!(saved_msg.contains("Saved") && saved_msg.contains('2'));
            assert_ne!(ext_msg, saved_msg);
        }
        assert!(
            format_opened_with_violations_toast(UiLanguage::Ko, "X", 1, true)
                .contains("자동 보정 없음")
        );
        assert!(
            format_opened_with_violations_toast(UiLanguage::En, "X", 1, true)
                .contains("no auto-snap")
        );
        assert!(
            format_opened_with_violations_toast(UiLanguage::Ja, "X", 1, true)
                .contains("自動補正なし")
        );
    }
}
