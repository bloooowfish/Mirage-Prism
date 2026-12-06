use glam::Vec3;

use super::ViewportEnv;
use crate::editor::gizmo::hit_test_gizmo_2d;
use crate::editor::picking::PickRay;
use crate::editor::selection::{SelectionMode, SelectionState};
use crate::housing_scene::ids::{
    ExteriorSurroundings, FixtureSlot, HouseSize, ObjectId, SceneOwner, ZoneScope,
};
use crate::ui::editor::fixtures_drawer::floors_for_size;
use crate::ui::editor::{BottomDockTab, EditorUiState, FixtureFloorTab};
use crate::window::arbitration::{GizmoHandle, KeyMods, PickSelectOp};
use crate::window::editor_bridge::EditorRuntime;

impl EditorRuntime {
    pub(super) fn pick_viewport_lmb_down(
        &mut self,
        px: [f32; 2],
        ctx: &mut ViewportEnv<'_>,
    ) -> (Option<GizmoHandle>, Option<ObjectId>) {
        self.viewport.last_click_hits.clear();
        self.viewport.last_click_shell_hit = None;
        let (vp, inv_vp, size) = self.viewport_matrices(ctx.camera);
        let hit_scale = self.viewport.last_ui_ppp.max(1.0);
        if let Some(basis) = self.compute_gizmo_basis(ctx.camera, ctx.options.scene.show_furniture)
            && let Some(handle) = hit_test_gizmo_2d(
                px,
                &basis,
                vp,
                size,
                ctx.camera.pos,
                self.viewport.arbitrator.tool(),
                hit_scale,
            )
        {
            return (Some(handle), None);
        }
        let Some(ray) = PickRay::from_screen_px(inv_vp, px, size) else {
            return (None, None);
        };
        let pick = self.live.pick_viewport_ray(
            ctx.renderer,
            ctx.assets,
            &ray,
            ctx.options.scene.show_furniture,
        );
        self.viewport.last_click_hits = pick
            .placed_hits
            .iter()
            .filter_map(|h| match h.owner {
                SceneOwner::Placed(id) => Some(id),
                _ => None,
            })
            .collect();
        if self.viewport.last_click_hits.is_empty() {
            let scope = self.session.active_scope();
            let surroundings = self
                .session
                .document
                .exterior
                .as_ref()
                .map_or(ExteriorSurroundings::MeadowStudio, |e| e.surroundings);
            let scene_bounds = ctx.renderer.scene_bounds();
            self.viewport.last_click_shell_hit = pick.first_shell_hit.and_then(|h| {
                classify_shell_click_hit(h.owner, h.world_pos, scope, surroundings, scene_bounds)
            });
        }
        (None, self.viewport.last_click_hits.first().copied())
    }

    pub(super) fn update_idle_hover_with_views(
        &mut self,
        px: [f32; 2],
        camera: &crate::renderer::camera::Camera,
        renderer: &mut crate::renderer::Renderer,
        assets: &mut crate::assets::GameAssets,
        show_furniture: bool,
    ) {
        let (vp, inv_vp, size) = self.viewport_matrices(camera);
        let hit_scale = self.viewport.last_ui_ppp.max(1.0);
        if let Some(basis) = self.compute_gizmo_basis(camera, show_furniture)
            && let Some(handle) = hit_test_gizmo_2d(
                px,
                &basis,
                vp,
                size,
                camera.pos,
                self.viewport.arbitrator.tool(),
                hit_scale,
            )
        {
            self.viewport.hovered_gizmo_handle = Some(handle);
            self.viewport.hovered_owner = None;
            return;
        }
        self.viewport.hovered_gizmo_handle = None;
        let Some(ray) = PickRay::from_screen_px(inv_vp, px, size) else {
            self.viewport.hovered_owner = None;
            return;
        };
        let pick = self
            .live
            .pick_viewport_ray(renderer, assets, &ray, show_furniture);
        self.viewport.hovered_owner = pick.placed_hits.first().map(|h| h.owner);
    }

    pub(super) fn apply_pick_click(
        &mut self,
        hit: Option<ObjectId>,
        op: PickSelectOp,
        cycle_index: usize,
        ctx: &mut ViewportEnv<'_>,
    ) {
        // Visibility can change between the press that captured a hit and its release.
        if !ctx.options.scene.show_furniture && hit.is_some() {
            return;
        }
        let prev = self.session.selection.ordered_ids().to_vec();
        let shell_hit = self.viewport.last_click_shell_hit.take();
        let scope = self.session.active_scope();
        match op {
            PickSelectOp::Clear => self.session.selection.clear(),
            PickSelectOp::Replace => {
                if let Some(id) = hit {
                    self.session.select(&[id], SelectionMode::Replace, false);
                }
            }
            PickSelectOp::CycleNext => {
                let chosen = if !self.viewport.last_click_hits.is_empty() {
                    Some(
                        self.viewport.last_click_hits
                            [cycle_index % self.viewport.last_click_hits.len()],
                    )
                } else {
                    hit
                };
                if let Some(id) = chosen {
                    self.session.select(&[id], SelectionMode::Replace, false);
                }
            }
            PickSelectOp::Toggle => {
                if let Some(id) = hit {
                    let expanded = SelectionState::expand_with_groups(
                        &self.session.document,
                        scope,
                        &[id],
                        false,
                    );
                    let mode = if !expanded.is_empty()
                        && expanded
                            .iter()
                            .all(|&member| self.session.selection.contains(member))
                    {
                        SelectionMode::Remove
                    } else {
                        SelectionMode::Add
                    };
                    self.session.select(&expanded, mode, true);
                }
            }
            PickSelectOp::Add => {
                if let Some(id) = hit {
                    self.session.select(&[id], SelectionMode::Add, false);
                }
            }
        }
        self.auto_attach_deselected_wall_items(&prev, ctx.renderer, ctx.assets, ctx.options);
        if op == PickSelectOp::Clear {
            apply_shell_click_to_ui_state(
                &mut self.ui_state,
                self.session.active_scope(),
                self.session.document.shell.size,
                !prev.is_empty(),
                shell_hit,
            );
        }
        self.switch_to_scene_tab_on_selection();
    }

    pub(super) fn commit_marquee(
        &mut self,
        start_px: [f32; 2],
        end_px: [f32; 2],
        mods: KeyMods,
        ctx: &mut ViewportEnv<'_>,
    ) {
        self.viewport.active_marquee = None;
        let prev = self.session.selection.ordered_ids().to_vec();
        let (vp, _, size) = self.viewport_matrices(ctx.camera);
        let ids = self.live.marquee_select(
            ctx.renderer,
            vp,
            start_px,
            end_px,
            size,
            ctx.options.scene.show_furniture,
        );
        let mode = if mods.ctrl {
            SelectionMode::Toggle
        } else if mods.shift {
            SelectionMode::Add
        } else {
            SelectionMode::Replace
        };
        self.session.select(&ids, mode, false);
        self.auto_attach_deselected_wall_items(&prev, ctx.renderer, ctx.assets, ctx.options);
        self.switch_to_scene_tab_on_selection();
    }
}

pub(crate) fn classify_shell_click_hit(
    owner: SceneOwner,
    world_pos: Vec3,
    scope: ZoneScope,
    surroundings: ExteriorSurroundings,
    scene_bounds: (Vec3, Vec3),
) -> Option<SceneOwner> {
    match owner {
        SceneOwner::Fixture(_) => Some(owner),
        SceneOwner::Shell => {
            if scope == ZoneScope::Interior
                || matches!(surroundings, ExteriorSurroundings::FlatStudio)
            {
                return Some(SceneOwner::Shell);
            }
            let (bmin, bmax) = scene_bounds;
            if bmin.is_finite() && bmax.is_finite() {
                let pad = Vec3::splat(1.5);
                let min = bmin - pad;
                let max = bmax + pad;
                if world_pos.cmpge(min).all() && world_pos.cmple(max).all() {
                    return Some(SceneOwner::Shell);
                }
            }
            None
        }
        SceneOwner::Placed(_) => None,
    }
}

pub(crate) fn apply_shell_click_to_ui_state(
    ui_state: &mut EditorUiState,
    scope: ZoneScope,
    size: HouseSize,
    had_prev_selection: bool,
    shell_hit: Option<SceneOwner>,
) -> bool {
    if had_prev_selection {
        return false;
    }
    let Some(owner) = shell_hit else {
        return false;
    };
    ui_state.select_bottom_tab(BottomDockTab::Fixtures);
    if scope == ZoneScope::Interior
        && let SceneOwner::Fixture(slot) = owner
    {
        let floor_tab = match slot {
            FixtureSlot::GroundWalls | FixtureSlot::GroundFloor | FixtureSlot::GroundChandelier => {
                Some(FixtureFloorTab::Ground)
            }
            FixtureSlot::TopWalls | FixtureSlot::TopFloor | FixtureSlot::TopChandelier => {
                Some(FixtureFloorTab::Top)
            }
            FixtureSlot::CellarWalls | FixtureSlot::CellarFloor | FixtureSlot::CellarChandelier => {
                Some(FixtureFloorTab::Cellar)
            }
            FixtureSlot::GrandChandelier
            | FixtureSlot::InteriorWindow
            | FixtureSlot::InteriorDoor
            | FixtureSlot::Exterior(_) => None,
        };
        if let Some(tab) = floor_tab
            && floors_for_size(size).contains(&tab)
        {
            ui_state.fixtures.floor_tab = tab;
        }
    }
    true
}
