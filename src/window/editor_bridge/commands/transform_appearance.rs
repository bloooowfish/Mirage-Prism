use glam::Vec3;

use super::{CommandDispatchEnv, EditorRuntime};
use crate::assets::GameAssets;
use crate::editor::command::MergeKey;
use crate::editor::document::Transform3D;
use crate::editor::transforms::{
    align_objects, distribute_objects, mirror_objects, rotate_objects, set_objects_axis,
    set_objects_yaw, translate_objects,
};
use crate::housing_scene::ids::{
    ExteriorSurroundings, HouseSize, HousingDistrict, ObjectId, ZoneScope,
};
use crate::renderer::camera::Camera;
use crate::renderer::{RenderOptions, Renderer};
use crate::ui::editor::{AppearanceCmd, TransformCmd};

impl EditorRuntime {
    pub(super) fn handle_transform_cmd(
        &mut self,
        cmd: TransformCmd,
        env: &mut CommandDispatchEnv<'_>,
    ) {
        let scope = self.session.active_scope();
        match cmd {
            TransformCmd::BeginTransformGesture { label } => {
                self.begin_transform_gesture(scope, label, env);
            }
            TransformCmd::PreviewTransformGesture { entries } => {
                if !entries.is_empty()
                    && entries
                        .iter()
                        .all(|(id, _)| self.viewport.active_gesture_ids.contains(id))
                {
                    self.preview_transform(env.renderer, env.assets, env.options, entries);
                }
            }
            TransformCmd::CommitTransformGesture => {
                self.finish_inspector_drag(env.renderer, env.assets, env.options, true);
            }
            TransformCmd::CancelTransformGesture => {
                self.finish_inspector_drag(env.renderer, env.assets, env.options, false);
            }
            TransformCmd::SetObjectTransform { id, transform } => {
                self.execute_snapped_transforms(
                    env,
                    "Set transform",
                    Some(MergeKey::Nudge(vec![id])),
                    false,
                    vec![(id, transform)],
                );
            }
            TransformCmd::SetSelectedAxis { axis, value } => {
                let (editable, _) = self
                    .session
                    .selection
                    .partition_editable(&self.session.document, scope);
                let entries =
                    set_objects_axis(&self.session.document, scope, &editable, axis, value);
                self.execute_snapped_transforms(env, "Set transform", None, false, entries);
            }
            TransformCmd::SetSelectedYaw { yaw_rad } => {
                let (editable, _) = self
                    .session
                    .selection
                    .partition_editable(&self.session.document, scope);
                let entries = set_objects_yaw(&self.session.document, scope, &editable, yaw_rad);
                self.execute_snapped_transforms(env, "Set transform", None, false, entries);
            }
            TransformCmd::TranslateSelected {
                delta,
                space,
                merge,
            } => {
                let (editable, _) = self
                    .session
                    .selection
                    .partition_editable(&self.session.document, scope);
                let entries = translate_objects(
                    &self.session.document,
                    scope,
                    &editable,
                    delta,
                    space,
                    self.session.selection.primary(),
                );
                let merge_key = merge.then_some(MergeKey::Nudge(editable));
                self.execute_snapped_transforms(env, "Move furniture", merge_key, false, entries);
            }
            TransformCmd::RotateSelected { delta_rad, pivot } => {
                let (editable, _) = self
                    .session
                    .selection
                    .partition_editable(&self.session.document, scope);
                let entries = rotate_objects(
                    &self.session.document,
                    scope,
                    &editable,
                    delta_rad,
                    pivot,
                    self.session.selection.primary(),
                    self.session.snap,
                );
                self.execute_snapped_transforms(env, "Rotate furniture", None, false, entries);
            }
            TransformCmd::DropSelectedToFloor => {
                self.drop_selected_to_floor(env);
            }
            TransformCmd::AlignSelected { axis, mode } => {
                let (editable, _) = self
                    .session
                    .selection
                    .partition_editable(&self.session.document, scope);
                let entries = align_objects(
                    &self.session.document,
                    scope,
                    &editable,
                    axis,
                    mode,
                    self.session.selection.primary(),
                );
                self.execute_snapped_transforms(env, "Align furniture", None, true, entries);
            }
            TransformCmd::DistributeSelected { axis } => {
                let (editable, _) = self
                    .session
                    .selection
                    .partition_editable(&self.session.document, scope);
                let entries = distribute_objects(&self.session.document, scope, &editable, axis);
                self.execute_snapped_transforms(env, "Distribute furniture", None, true, entries);
            }
            TransformCmd::MirrorSelected {
                axis,
                mirror_rotation,
            } => {
                let (editable, _) = self
                    .session
                    .selection
                    .partition_editable(&self.session.document, scope);
                let entries = mirror_objects(
                    &self.session.document,
                    scope,
                    &editable,
                    axis,
                    mirror_rotation,
                );
                self.execute_snapped_transforms(env, "Mirror furniture", None, true, entries);
            }
        }
    }

    fn begin_transform_gesture(
        &mut self,
        scope: ZoneScope,
        label: String,
        env: &mut CommandDispatchEnv<'_>,
    ) {
        let (editable, _) = self
            .session
            .selection
            .partition_editable(&self.session.document, scope);
        if editable.is_empty() {
            return;
        }
        let objects = self.session.document.scope_objects(scope);
        let initial: Vec<(ObjectId, Transform3D)> = editable
            .iter()
            .filter_map(|&id| {
                objects
                    .iter()
                    .find(|o| o.id == id)
                    .map(|o| (id, o.transform))
            })
            .collect();
        if self.begin_transform(env.renderer, env.assets, env.options, label, &editable) {
            self.prewarm_radii_for_objects(env.renderer, env.assets, scope, &editable);
            self.viewport.active_gesture_ids = editable;
            self.viewport.active_gesture_initial = initial;
        }
    }

    pub(in crate::window) fn cancel_inspector_drag(
        &mut self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        options: &mut RenderOptions,
    ) {
        let inspector = &mut self.ui_state.inspector;
        let single = inspector.active_single_drag.take();
        let multi = inspector.active_multi_drag.take();
        if single.is_some() || multi.is_some() || !self.viewport.active_gesture_initial.is_empty() {
            self.finish_inspector_drag(renderer, assets, options, false);
        }
    }

    fn finish_inspector_drag(
        &mut self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        options: &mut RenderOptions,
        commit: bool,
    ) {
        let initial = std::mem::take(&mut self.viewport.active_gesture_initial);
        self.viewport.active_gesture_ids.clear();
        if initial.is_empty() {
            return;
        }
        self.finish_transform_drag(renderer, assets, options, &initial, commit);
    }

    pub(super) fn handle_appearance_cmd(
        &mut self,
        cmd: AppearanceCmd,
        env: &mut CommandDispatchEnv<'_>,
    ) {
        let now_ms = self.now_ms();
        match cmd {
            AppearanceCmd::DyeSelected { stain } => {
                let catalog = self.assets.catalog.clone();
                let mut outcome = crate::editor::DyeSelectionOutcome::default();
                let ok = self.edit_scene(env.renderer, env.assets, env.options, |session| {
                    let (out, deltas) =
                        session.dye_selected_with_catalog(stain, catalog.as_deref(), now_ms)?;
                    outcome = out;
                    Ok(deltas)
                });
                if ok && outcome.skipped_undyeable > 0 {
                    let lang = self.ui_state.prefs.ui_lang;
                    if outcome.applied == 0 {
                        self.show_warning_toast(lang.t("cmd.dye_none_supported"));
                    } else {
                        let applied = outcome.applied.to_string();
                        let skipped = outcome.skipped_undyeable.to_string();
                        self.show_toast(lang.tf(
                            "cmd.dye_applied_skipped",
                            &[("applied", &applied), ("skipped", &skipped)],
                        ));
                    }
                }
            }
            AppearanceCmd::SetObjectCustomData {
                id,
                material_item_key,
                sgb_state,
                object_data,
            } => {
                let prev_preview = self.preview;
                let prev_sgb = self
                    .session
                    .document
                    .scope_objects(self.session.active_scope())
                    .iter()
                    .find(|obj| obj.id == id)
                    .map(|obj| obj.sgb_state);
                if let Some(prev) = prev_sgb {
                    self.preview.release_sgb_state_if_changed(prev, sgb_state);
                }
                if !self.edit_scene(env.renderer, env.assets, env.options, |session| {
                    session.set_custom_data(id, material_item_key, sgb_state, *object_data, now_ms)
                }) {
                    self.preview = prev_preview;
                }
            }
            AppearanceCmd::SetRenovation { renovation_row_id } => {
                let prev_preview = self.preview;
                self.preview.release_territory();
                if !self.transition_session(env, |session| {
                    let mut shell = session.document.shell.clone();
                    let mut fixtures = session.document.interior.fixtures.clone();
                    shell.renovation_row_id = renovation_row_id;
                    fixtures.renovation_row_id = renovation_row_id;
                    session.set_shell_config(shell, Some(fixtures), now_ms)
                }) {
                    self.preview = prev_preview;
                }
            }
            AppearanceCmd::SetShellSizeDistrict { size, district } => {
                let prev_preview = self.preview;
                self.preview.release_territory();
                if !self.transition_session(env, |session| {
                    let mut shell = session.document.shell.clone();
                    if size.is_single_room() {
                        shell.active_scope = ZoneScope::Interior;
                    }
                    shell.size = size;
                    shell.district = district;
                    shell.territory_override = None;
                    session.set_shell_config(shell, None, now_ms)
                }) {
                    self.preview = prev_preview;
                }
            }
            AppearanceCmd::ConfirmHouseSizeReset { size, district } => {
                let prev_preview = self.preview;
                self.preview.release_territory();
                if !self.transition_session(env, |session| {
                    session.reset_for_house_size(size, district, now_ms)
                }) {
                    self.preview = prev_preview;
                }
            }
            AppearanceCmd::SetInteriorFixtures { fixtures } => {
                self.apply_interior_fixtures_cmd(*fixtures, now_ms, env);
            }
            AppearanceCmd::SetExteriorFixtures { fixtures } => {
                self.apply_exterior_fixtures_cmd(*fixtures, now_ms, env);
            }
            AppearanceCmd::SetExteriorEntrance { entrance } => {
                self.edit_scene(env.renderer, env.assets, env.options, |session| {
                    session.set_exterior_entrance(entrance, now_ms)
                });
            }
            AppearanceCmd::SetExteriorSurroundings(mut surroundings) => {
                if let ExteriorSurroundings::Ward {
                    district,
                    plot_number,
                } = &mut surroundings
                {
                    self.ensure_ward_plots_cached(*district, env.assets);
                    let shell_size = self.session.document.shell.size;
                    if let Some(plots) = self.ui_state.ward_plots_cache.get(district)
                        && !plots.is_empty()
                        && !plots
                            .iter()
                            .any(|p| p.plot_number == *plot_number && p.size == shell_size)
                        && let Some(first_match) = plots.iter().find(|p| p.size == shell_size)
                    {
                        *plot_number = first_match.plot_number;
                    }
                }
                self.edit_scene(env.renderer, env.assets, env.options, |session| {
                    session.set_exterior_surroundings(surroundings, now_ms)
                });
            }
        }
    }

    fn apply_interior_fixtures_cmd(
        &mut self,
        mut fixtures: crate::db::StoredHouseInterior,
        now_ms: u64,
        env: &mut CommandDispatchEnv<'_>,
    ) {
        let size = self.session.document.shell.size;
        if !size.is_single_room()
            && let (Some(cat), Some(ext)) = (
                self.assets.catalog.as_deref(),
                self.session.document.exterior.as_ref(),
            )
            && cat.active_united_exterior(&ext.fixtures, size).is_some()
        {
            fixtures.window_style = ext.fixtures.windows_id as u16;
            fixtures.window_stain = ext.fixtures.windows_stain;
            fixtures.door_style = ext.fixtures.door_id as u16;
            fixtures.door_stain = ext.fixtures.door_stain;
        }
        if fixtures == self.session.document.interior.fixtures {
            return;
        }
        let prev_preview = self.preview;
        self.preview
            .release_interior_fixture_edits(&self.session.document.interior.fixtures, &fixtures);
        if !self.edit_scene(env.renderer, env.assets, env.options, |session| {
            session.set_interior_fixtures(fixtures, now_ms)
        }) {
            self.preview = prev_preview;
        }
    }

    fn apply_exterior_fixtures_cmd(
        &mut self,
        fixtures: crate::db::StoredHouseExterior,
        now_ms: u64,
        env: &mut CommandDispatchEnv<'_>,
    ) {
        let size = self.session.document.shell.size;
        let synced_int =
            if !size.is_single_room()
                && let Some(cat) = self.assets.catalog.as_deref()
            {
                let is_united = cat.active_united_exterior(&fixtures, size).is_some();
                let was_united =
                    self.session.document.exterior.as_ref().is_some_and(|ext| {
                        cat.active_united_exterior(&ext.fixtures, size).is_some()
                    });
                if is_united || was_united {
                    let mut next_int = self.session.document.interior.fixtures.clone();
                    next_int.window_style = fixtures.windows_id as u16;
                    next_int.window_stain = fixtures.windows_stain;
                    next_int.door_style = fixtures.door_id as u16;
                    next_int.door_stain = fixtures.door_stain;
                    (next_int != self.session.document.interior.fixtures).then_some(next_int)
                } else {
                    None
                }
            } else {
                None
            };
        let prev_preview = self.preview;
        if let Some(ref next_int) = synced_int {
            self.preview
                .release_interior_fixture_edits(&self.session.document.interior.fixtures, next_int);
        }
        if !self.edit_scene(env.renderer, env.assets, env.options, |session| {
            session.set_exterior_fixtures_with_interior(fixtures, synced_int, now_ms)
        }) {
            self.preview = prev_preview;
        }
    }

    pub(in crate::window) fn ensure_ward_plots_cached(
        &mut self,
        district: HousingDistrict,
        assets: &mut GameAssets,
    ) {
        if self
            .ui_state
            .ward_plots_cache
            .get(&district)
            .is_some_and(|plots| !plots.is_empty())
        {
            return;
        }
        match crate::housing_scene::ward_terrain::discover_ward_plots(assets, district) {
            Ok(plots) if !plots.is_empty() => {
                self.ui_state.ward_plots_cache.insert(district, plots);
            }
            Ok(_) => {}
            Err(err) => {
                tracing::error!(target: "mirage_prism::editor::commands", operation = "ward_plots_read", error_kind = crate::logging::error_kind(&err), "Editor operation failed");
            }
        }
    }

    pub(super) fn switch_active_scope(
        &mut self,
        scope: ZoneScope,
        env: &mut CommandDispatchEnv<'_>,
    ) {
        let size = self.session.document.shell.size;
        if scope == ZoneScope::Exterior && size.is_single_room() {
            self.show_warning_toast(
                self.ui_state
                    .prefs
                    .ui_lang
                    .t("cmd.exterior_unavailable_single_room"),
            );
            return;
        }
        if self.session.document.shell.active_scope == scope {
            return;
        }
        let catalog = self.assets.catalog.clone();
        self.transition_session(env, move |session| {
            let deltas = session.switch_active_scope(scope)?;
            if scope == ZoneScope::Exterior {
                super::super::ensure_default_exterior_fixtures(
                    &mut session.document,
                    catalog.as_deref(),
                );
            }
            Ok(deltas)
        });
        let active_scope = self.session.active_scope();
        if self
            .ui_state
            .catalog
            .role
            .is_some_and(|r| r.scope() != active_scope)
        {
            self.ui_state.catalog.role = None;
        }
    }
}

pub(in crate::window) fn reposition_camera_for_scope(
    camera: &mut Camera,
    scope: ZoneScope,
    size: HouseSize,
) {
    let fov_y_rad = camera.fov_y_rad;
    let move_speed = camera.move_speed;
    let mut next = match scope {
        ZoneScope::Interior => Camera::default(),
        ZoneScope::Exterior => match size {
            HouseSize::Small => {
                Camera::look_at(Vec3::new(0.0, 8.5, 22.0), Vec3::new(0.0, 3.0, -2.0))
            }
            HouseSize::Medium => {
                Camera::look_at(Vec3::new(0.0, 10.5, 28.0), Vec3::new(0.0, 3.5, -2.0))
            }
            HouseSize::Large | HouseSize::Apartment | HouseSize::FcRoom => {
                Camera::look_at(Vec3::new(0.0, 13.5, 38.0), Vec3::new(0.0, 4.0, -2.0))
            }
        },
    };
    next.fov_y_rad = fov_y_rad;
    next.move_speed = move_speed;
    *camera = next;
}
