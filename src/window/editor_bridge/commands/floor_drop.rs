use glam::Vec3;

use super::{CommandDispatchEnv, EditorRuntime};
use crate::assets::pcb::{PCB_MAT_FLOOR, PCB_MAT_TABLETOP};
use crate::editor::picking::PickRay;
use crate::housing_scene::ids::{SceneOwner, ZoneScope};

impl EditorRuntime {
    pub(super) fn drop_selected_to_floor(&mut self, env: &mut CommandDispatchEnv<'_>) {
        let scope = self.session.active_scope();
        let (editable, _) = self
            .session
            .selection
            .partition_editable(&self.session.document, scope);
        if editable.is_empty() {
            return;
        }
        let exclude: Vec<SceneOwner> = editable.iter().map(|&id| SceneOwner::Placed(id)).collect();
        let mut entries = Vec::with_capacity(editable.len());
        for &id in &editable {
            let Some(mut next) = self
                .session
                .document
                .scope_objects(scope)
                .iter()
                .find(|o| o.id == id)
                .map(|o| o.transform)
            else {
                continue;
            };
            let mut target_y = self.drop_target_y(env, scope, &exclude, next.pos);
            if target_y.abs() < 1e-4 {
                target_y = 0.0;
            }
            next.pos[1] = target_y;
            entries.push((id, next));
        }
        if !entries.is_empty() {
            self.execute_snapped_transforms(env, "Drop to floor", None, false, entries);
        }
    }

    fn drop_target_y(
        &mut self,
        env: &mut CommandDispatchEnv<'_>,
        scope: ZoneScope,
        exclude: &[SceneOwner],
        [px, py, pz]: [f32; 3],
    ) -> f32 {
        if scope == ZoneScope::Exterior {
            return self
                .live
                .shell_collision()
                .raycast_down(Vec3::new(px, py.max(0.0) + 0.5, pz), 32.0, PCB_MAT_FLOOR)
                .map(|h| h.point.y)
                .or_else(|| {
                    let ray = PickRay {
                        origin: Vec3::new(px, py + 0.2, pz),
                        dir: -Vec3::Y,
                    };
                    self.live
                        .surface_raycast(
                            env.renderer,
                            env.assets,
                            &ray,
                            exclude,
                            env.options.scene.show_furniture,
                        )
                        .map(|h| h.world_pos.y)
                })
                .unwrap_or(0.0);
        }
        let primary_ray = PickRay {
            origin: Vec3::new(px, py + 0.05, pz),
            dir: -Vec3::Y,
        };
        self.live
            .surface_raycast(
                env.renderer,
                env.assets,
                &primary_ray,
                exclude,
                env.options.scene.show_furniture,
            )
            .map(|h| h.world_pos.y)
            .or_else(|| {
                let fallback_ray = PickRay {
                    origin: Vec3::new(px, py.max(0.0) + 4.0, pz),
                    dir: -Vec3::Y,
                };
                self.live
                    .surface_raycast(
                        env.renderer,
                        env.assets,
                        &fallback_ray,
                        exclude,
                        env.options.scene.show_furniture,
                    )
                    .map(|h| h.world_pos.y)
            })
            .or_else(|| {
                self.live
                    .shell_collision()
                    .raycast_down(
                        Vec3::new(px, py.max(0.0) + 4.0, pz),
                        32.0,
                        PCB_MAT_FLOOR | PCB_MAT_TABLETOP,
                    )
                    .map(|h| h.point.y)
            })
            .unwrap_or(0.0)
    }
}
