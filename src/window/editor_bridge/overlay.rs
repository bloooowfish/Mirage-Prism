use anyhow::Result;
use windows::Win32::Graphics::Direct3D11::ID3D11Device;

use super::EditorRuntime;
use crate::assets::GameAssets;
use crate::editor::designs::PlacementTarget;
use crate::editor::document::{PlacedObject, Transform3D};
use crate::editor::validation::{
    ObjectValidation, ValidationIssueKind, ValidationSeverity, validate_single_candidate,
};
use crate::editor_overlay::{EditorOverlayFrame, GhostPreviewSpec, GhostVisualStatus};
use crate::housing_scene::ids::{ObjectId, SceneOwner, ZoneScope};
use crate::i18n::UiLanguage;
use crate::renderer::Renderer;
use crate::renderer::camera::Camera;
use crate::ui::editor::GizmoOverlayState;
use crate::window::arbitration::WorkspaceMode;

#[derive(Clone, PartialEq, Eq)]
pub(in crate::window) enum PlacementTargetCacheKey {
    Furniture {
        scope: ZoneScope,
        catalog_id: u16,
        item_id: u32,
    },
    Design {
        id: String,
        len: usize,
    },
}

#[derive(Clone, PartialEq, Eq)]
pub(in crate::window) struct GhostValidationCacheKey {
    scope: ZoneScope,
    target: PlacementTargetCacheKey,
    hover_pos_bits: [u32; 3],
    hover_valid: bool,
    yaw_bits: u32,
    doc_rev: u64,
    catalog_ptr: usize,
    shell_tris: usize,
    over_limit: bool,
}

impl EditorRuntime {
    pub(in crate::window) fn build_gizmo_overlay_state(
        &self,
        camera: &Camera,
        show_furniture: bool,
    ) -> Option<GizmoOverlayState> {
        let basis = self.compute_gizmo_basis(camera, show_furniture)?;
        let (vp, _, _) = self.viewport_matrices(camera);
        let drag = self.viewport.active_gizmo_drag.as_ref();
        Some(GizmoOverlayState {
            basis,
            vp,
            camera_pos: camera.pos,
            tool: self.viewport.arbitrator.tool(),
            hovered: self.viewport.hovered_gizmo_handle,
            active: drag.map(|d| d.handle),
            rotate_delta_rad: drag.and_then(|d| d.current_yaw_delta),
            pos_delta: drag.and_then(|d| d.current_pos_delta),
        })
    }

    pub(in crate::window) fn build_overlay_frame(
        &mut self,
        camera: &Camera,
        show_furniture: bool,
    ) -> EditorOverlayFrame {
        if self.viewport.arbitrator.mode() != WorkspaceMode::Edit {
            return EditorOverlayFrame::default();
        }
        let gizmo_basis = self.compute_gizmo_basis(camera, show_furniture);
        let selected_owners: Vec<SceneOwner> = if show_furniture {
            self.session
                .selection
                .ordered_ids()
                .iter()
                .copied()
                .map(SceneOwner::Placed)
                .collect()
        } else {
            Vec::new()
        };
        let mut error_owners = Vec::new();
        if show_furniture && self.view_flags.show_validation_highlights {
            for (&id, val) in &self.cached_validation.per_object {
                let owner = SceneOwner::Placed(id);
                if selected_owners.contains(&owner) {
                    continue;
                }
                if has_viewport_highlight_error(val) {
                    error_owners.push(owner);
                }
            }
        }
        let ghosts = self.build_ghost_overlay_specs(show_furniture);
        let show_grid = self.view_flags.show_snap_grid
            || (show_furniture && self.viewport.active_gizmo_drag.is_some())
            || !ghosts.is_empty();
        let grid_y = show_grid.then_some(if let Some(h) = self.viewport.ghost_hover {
            h.world_pos.y
        } else if let Some(b) = gizmo_basis {
            b.origin.y
        } else {
            0.0
        });
        EditorOverlayFrame {
            active: true,
            show_furniture,
            selected_owners,
            hovered_owner: self
                .viewport
                .hovered_owner
                .filter(|owner| show_furniture || !matches!(owner, SceneOwner::Placed(_))),
            error_owners,
            grid_y,
            grid_step: self.session.snap.grid_step.unwrap_or(0.25),
            ghosts,
            show_light_helpers: self.view_flags.show_light_helpers,
            marquee_rect_px: self.viewport.active_marquee,
        }
    }

    pub(super) fn validate_placement_row(
        &self,
        scope: ZoneScope,
        catalog_id: u16,
        item_id: u32,
    ) -> Result<()> {
        let expected = self
            .live
            .housing_assets()
            .housing_item_id(scope, catalog_id)
            .or_else(|| {
                self.assets
                    .catalog
                    .as_ref()?
                    .furniture_by_catalog(scope, catalog_id)
                    .map(|f| f.item_id)
            });
        anyhow::ensure!(
            expected.is_some(),
            "No {scope:?} catalogue entry #{catalog_id} (item {item_id})"
        );
        if let Some(expected) = expected.filter(|id| *id != 0 && item_id != 0 && *id != item_id) {
            anyhow::bail!(
                "{scope:?} catalogue #{catalog_id} is item {expected}, but the source specifies item {item_id}"
            );
        }
        Ok(())
    }

    fn ghost_status_for_candidate(
        &self,
        scope: ZoneScope,
        candidate: PlacedObject,
        hover_valid: bool,
        over_limit: bool,
    ) -> GhostVisualStatus {
        let shell_colliding = self
            .check_object_shell_collision(scope, candidate.catalog_id, candidate.transform)
            .is_colliding();
        if !hover_valid || shell_colliding {
            return GhostVisualStatus::Invalid;
        }
        let existing = self.session.document.scope_objects(scope);
        let size = self.session.document.shell.size;
        let val = validate_single_candidate(
            &candidate,
            existing,
            scope,
            size,
            self.assets.catalog.as_deref(),
            Some(self.live.shell_collision()),
        );
        ghost_status_from_validation(&val, over_limit)
    }

    fn build_ghost_overlay_specs(&mut self, show_furniture: bool) -> Vec<GhostPreviewSpec> {
        let drag_ghosts = if show_furniture {
            self.build_drag_collision_ghosts()
        } else {
            Vec::new()
        };
        let Some(ghost) = self.active_ghost() else {
            return drag_ghosts;
        };
        let Some(hover) = self.viewport.ghost_hover else {
            return drag_ghosts;
        };
        let scope = self.session.active_scope();
        let budget = self.session.budget_status(scope);
        let sentinel_id = ObjectId::new(u64::MAX).expect("u64::MAX is non-zero");

        let target_key = match &self.viewport.placement_target {
            Some(PlacementTarget::Design(design)) => PlacementTargetCacheKey::Design {
                id: design.id.as_str().to_owned(),
                len: design.items.len(),
            },
            Some(PlacementTarget::Furniture {
                scope: target_scope,
                catalog_id,
                item_id,
            }) => {
                if *target_scope != scope {
                    return drag_ghosts;
                }
                PlacementTargetCacheKey::Furniture {
                    scope: *target_scope,
                    catalog_id: *catalog_id,
                    item_id: *item_id,
                }
            }
            None => return drag_ghosts,
        };
        let over_limit = match &self.viewport.placement_target {
            Some(PlacementTarget::Design(design)) => {
                budget.used.saturating_add(design.items.len()) > budget.limit
            }
            _ => budget.over_limit,
        };
        let can_cache = self.viewport.active_gizmo_drag.is_none()
            && self.viewport.active_gesture_ids.is_empty();
        let cache_key = GhostValidationCacheKey {
            scope,
            target: target_key,
            hover_pos_bits: hover.world_pos.to_array().map(f32::to_bits),
            hover_valid: hover.valid,
            yaw_bits: ghost.yaw_rad.to_bits(),
            doc_rev: self.session.history.current_revision(),
            catalog_ptr: self
                .assets
                .catalog
                .as_ref()
                .map_or(0, |c| std::sync::Arc::as_ptr(c) as usize),
            shell_tris: self.live.shell_collision().triangles.len(),
            over_limit,
        };
        if can_cache
            && let Some((prev_key, prev_specs)) = &self.viewport.cached_ghost_specs
            && *prev_key == cache_key
        {
            let mut out = drag_ghosts;
            out.extend_from_slice(prev_specs);
            return out;
        }

        let mut placement_specs = Vec::new();
        match &self.viewport.placement_target {
            Some(PlacementTarget::Design(design)) => {
                let anchor = hover.world_pos.to_array();
                placement_specs.extend(design.items.iter().map(|item| {
                    let tf = crate::editor::designs::instantiate_design_item_transform(
                        item,
                        anchor,
                        ghost.yaw_rad,
                    );
                    let candidate = PlacedObject {
                        id: sentinel_id,
                        catalog_id: item.catalog_id,
                        item_id: item.item_id,
                        transform: tf,
                        ..PlacedObject::default()
                    };
                    let status =
                        self.ghost_status_for_candidate(scope, candidate, hover.valid, over_limit);
                    GhostPreviewSpec {
                        catalog_id: item.catalog_id,
                        scope,
                        world: tf.to_mat4(),
                        status,
                        overlay_existing: false,
                    }
                }));
            }
            Some(PlacementTarget::Furniture {
                catalog_id,
                item_id,
                ..
            }) => {
                let tf = Transform3D {
                    pos: hover.world_pos.to_array(),
                    rotation_rad: ghost.yaw_rad,
                };
                let candidate = PlacedObject {
                    id: sentinel_id,
                    catalog_id: *catalog_id,
                    item_id: *item_id,
                    transform: tf,
                    ..PlacedObject::default()
                };
                let status =
                    self.ghost_status_for_candidate(scope, candidate, hover.valid, over_limit);
                placement_specs.push(GhostPreviewSpec {
                    catalog_id: *catalog_id,
                    scope,
                    world: tf.to_mat4(),
                    status,
                    overlay_existing: false,
                });
            }
            None => {}
        }

        if can_cache {
            self.viewport.cached_ghost_specs = Some((cache_key, placement_specs.clone()));
        }
        let mut out = drag_ghosts;
        out.extend(placement_specs);
        out
    }

    pub(in crate::window) fn resize_overlay(
        &mut self,
        device: &ID3D11Device,
        width: u32,
        height: u32,
    ) -> Result<()> {
        if let Some(overlay) = self.overlay.as_mut() {
            overlay.resize(device, width, height)?;
        }
        Ok(())
    }

    pub(in crate::window) fn render_overlay(
        &mut self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        camera: &Camera,
        frame: &EditorOverlayFrame,
    ) -> Result<()> {
        crate::editor_overlay::render_editor_overlay(
            &mut self.overlay,
            renderer,
            self.live.housing_assets(),
            assets,
            camera,
            frame,
        )
    }
}

/// Exclude slot-limit overflow from 3D viewport red boxes; HUD/Outliner/Inspector still report it.
pub(crate) fn has_viewport_highlight_error(val: &ObjectValidation) -> bool {
    val.issues.iter().any(|issue| {
        issue.severity == ValidationSeverity::Error
            && !matches!(
                issue.kind,
                ValidationIssueKind::TotalSlotLimitExceeded { .. }
            )
    })
}

fn ghost_status_from_validation(
    val: &ObjectValidation,
    budget_over_limit: bool,
) -> GhostVisualStatus {
    if has_viewport_highlight_error(val) {
        return GhostVisualStatus::Invalid;
    }
    let over_limit = budget_over_limit
        || val.issues.iter().any(|issue| {
            matches!(
                issue.kind,
                ValidationIssueKind::TotalSlotLimitExceeded { .. }
            )
        });
    if over_limit {
        GhostVisualStatus::OverLimit
    } else {
        GhostVisualStatus::Valid
    }
}

pub(crate) fn format_missing_items_note(lang: UiLanguage, count: usize) -> String {
    let count = count.to_string();
    format!(
        " {}",
        lang.tf("bridge.missing_items_note", &[("count", &count)])
    )
}
