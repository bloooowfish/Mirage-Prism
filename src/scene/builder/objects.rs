use super::SceneBuilder;
use super::animation::ObjectAnimation;
use super::context::{InheritanceContext, ItemCustomContext, LayerAction, LayerContext};
use crate::assets::normalize_path;
use crate::scene::ids::SceneOwner;
use crate::scene::lighting::{
    classify_interior_bgpart_path, classify_interior_bgpart_slot, convert_light,
};
use crate::scene::{DrawItem, VfxInstance, eval_anim_chain};
use anyhow::Result;
use glam::{Affine3A, Mat4, Vec3, Vec4};
use physis::layer::{
    AnalyticColliderType, BgPartInstanceObject, CollisionBoxInstanceObject, InstanceObject,
    LayerEntryData, LightInstanceObject, ModelCollisionType, ShadowMode, TriggerBoxShape,
    VfxInstanceObject,
};
use std::collections::HashMap;

fn checked_effect_root(
    ctx: &LayerContext<'_>,
    obj: &InstanceObject,
    world: Mat4,
    root: Option<Mat4>,
) -> Option<Mat4> {
    let root = root.unwrap_or(world);
    if world.is_finite() && root.is_finite() {
        Some(root)
    } else {
        eprintln!(
            "[scene] non-finite effect transform in {} (instance {}, owner {:?})",
            ctx.inherited.tag_prefix, obj.instance_id, ctx.inherited.owner
        );
        None
    }
}

impl SceneBuilder<'_> {
    pub(super) fn process_instance(
        &mut self,
        obj: &InstanceObject,
        ctx: &LayerContext<'_>,
        custom: &mut ItemCustomContext,
        behavior: Option<&crate::scene::obsb::ObjectBehavior>,
    ) -> Result<()> {
        let node = ObjectAnimation::for_instance(obj, ctx, custom);
        match &obj.data {
            LayerEntryData::BgPart(bg) => self.add_bg_part(obj, bg, ctx, node, custom, behavior),
            LayerEntryData::SharedGroup(sg) => self.add_shared_group(obj, sg, ctx, node, custom),
            LayerEntryData::Light(light) => self.add_light(obj, light, ctx, node),
            LayerEntryData::Vfx(vfx) => self.add_vfx(obj, vfx, ctx, node),
            LayerEntryData::CollisionBox(cb) => {
                if !ctx.inherited.is_furniture
                    && ctx.inherited.collect_collision
                    && node.step_base_vis
                    && matches!(
                        ctx.inherited.owner,
                        SceneOwner::Shell | SceneOwner::Fixture(_)
                    )
                {
                    self.add_collision_box(cb, ctx.inherited.owner, node.static_world);
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    pub(super) fn add_bg_part(
        &mut self,
        obj: &InstanceObject,
        bg: &BgPartInstanceObject,
        ctx: &LayerContext<'_>,
        node: ObjectAnimation<'_>,
        custom: &mut ItemCustomContext,
        behavior: Option<&crate::scene::obsb::ObjectBehavior>,
    ) -> Result<()> {
        let InheritanceContext {
            parent_world,
            is_furniture,
            owner_furniture_id,
            is_chandelier,
            tag_prefix,
            ..
        } = ctx.inherited;
        let stain_linear = ctx.stain_linear;
        let ObjectAnimation {
            static_world,
            sgb_initial,
            step_base_vis,
            in_chain,
            eff_root_world,
            child_chain_owned,
            has_vis_track,
            init_ctx,
            anim_seed,
            ..
        } = node;
        let raw_path = bg.asset_path.value.as_str();
        if raw_path.is_empty() {
            if !is_furniture
                && ctx.inherited.collect_collision
                && matches!(
                    ctx.inherited.owner,
                    SceneOwner::Shell | SceneOwner::Fixture(_)
                )
            {
                self.collect_shell_pcb(bg, static_world, ctx.inherited.owner);
            }
            return Ok(());
        }
        let mdl_path = normalize_path(raw_path);
        if custom
            .aquarium
            .as_ref()
            .is_some_and(|aq| aq.trim_id > 0 && mdl_path.contains("_bas00.mdl"))
        {
            return Ok(());
        }

        let default_emissive =
            !sgb_initial.is_some_and(|s| s.emissive_off.contains(&obj.instance_id));
        let (eval_world, eval_emissive, eval_vis, eval_color_override) = if in_chain {
            let ev = eval_anim_chain(
                eff_root_world.unwrap_or(parent_world),
                &child_chain_owned,
                init_ctx,
                default_emissive,
                true,
                true,
            );
            (
                ev.world,
                ev.emissive,
                ev.visible,
                ev.color_override.unwrap_or([0.0; 4]),
            )
        } else {
            (static_world, default_emissive, step_base_vis, [0.0; 4])
        };

        if !eval_vis && !has_vis_track {
            if step_base_vis
                && !is_furniture
                && ctx.inherited.collect_collision
                && bg.collision_type != ModelCollisionType::None
                && matches!(
                    ctx.inherited.owner,
                    SceneOwner::Shell | SceneOwner::Fixture(_)
                )
            {
                self.collect_shell_pcb(bg, eval_world, ctx.inherited.owner);
            }
            self.invisible_bg_parts += 1;
            return Ok(());
        }

        let Some(meta) = self.ensure_mdl_meta(&mdl_path)? else {
            eprintln!("[scene] warning: missing MDL {mdl_path}");
            return Ok(());
        };

        let material_overrides =
            self.bg_material_overrides(&mdl_path, &meta, ctx, custom.material_item_key);
        let item_owner = if ctx.inherited.depth == 0 && ctx.fixtures.is_some() {
            classify_interior_bgpart_slot(&mdl_path)
                .map_or(ctx.inherited.owner, SceneOwner::Fixture)
        } else {
            ctx.inherited.owner
        };
        if !is_furniture
            && ctx.inherited.collect_collision
            && matches!(item_owner, SceneOwner::Shell | SceneOwner::Fixture(_))
        {
            self.collect_shell_pcb(bg, eval_world, item_owner);
        }

        let cast_dir_shadow =
            bg.world_light_shadow_mode != ShadowMode::ForceOff && (meta.mdl_flags1 & 0x01) == 0;
        let cast_omni_shadow =
            bg.object_light_shadow_mode != ShadowMode::ForceOff && (meta.mdl_flags1 & 0x02) == 0;
        let clip_distance = if bg.fade_out_distance.is_finite() && bg.fade_out_distance >= 1.0 {
            bg.fade_out_distance
        } else if meta.model_clip_distance.is_finite() && meta.model_clip_distance >= 1.0 {
            meta.model_clip_distance
        } else {
            0.0
        };

        let measure_shell = !is_furniture
            && ctx.inherited.collect_collision
            && ctx.inherited.owner == SceneOwner::Shell;
        self.expand_bounds(eval_world, meta.bounds_min, meta.bounds_max, measure_shell);
        let tag = if obj.name.value.is_empty() {
            tag_prefix.to_string()
        } else {
            format!("{}:{}", tag_prefix, obj.name.value)
        };
        let editor_hidden = ctx.inherited.editor_hidden;
        self.draw_items.push(DrawItem {
            receives_room_brightness: ctx.inherited.receives_room_brightness,
            mdl_path,
            material_overrides,
            world: eval_world,
            root_world: eff_root_world.unwrap_or(eval_world),
            stain_linear,
            default_stain_linear: ctx.default_stain_linear,
            is_furniture,
            owner: item_owner,
            owner_furniture_id,
            is_chandelier,
            cast_dir_shadow,
            cast_omni_shadow,
            clip_distance,
            emissive_enabled: eval_emissive,
            object_behavior: behavior.cloned(),
            shaft_light: None,
            emissive_override: eval_color_override,
            base_visible: step_base_vis,
            visible: eval_vis && !editor_hidden,
            editor_hidden,
            anim_seed,
            anim_chain: child_chain_owned,
            tag,
        });
        Ok(())
    }

    fn collect_shell_pcb(&mut self, bg: &BgPartInstanceObject, world: Mat4, owner: SceneOwner) {
        match bg.collision_type {
            ModelCollisionType::Replace => {
                if !bg.collision_asset_path.value.is_empty()
                    && let Some(pcb) = self.assets.load_pcb(&bg.collision_asset_path.value)
                {
                    self.shell_collision.append_pcb_owned(
                        owner,
                        &pcb,
                        world,
                        bg.collision_attributes.material_id,
                        bg.collision_attributes.material_mask,
                    );
                }
            }
            ModelCollisionType::Box => {
                let Some(ac) = bg.analytic_collider.as_ref() else {
                    return;
                };
                let ac_local = Mat4::from(Affine3A::from(ac.transform));
                let ac_world = world * ac_local;
                let material = if ac.material_id != 0 {
                    u64::from(ac.material_id)
                } else {
                    bg.collision_attributes.material_id
                };
                let bmin = Vec3::from(ac.bounds.min);
                let bmax = Vec3::from(ac.bounds.max);
                let has_bounds =
                    bmin.is_finite() && bmax.is_finite() && (bmax - bmin).max_element() > 1e-4;
                let (mn, mx) = if has_bounds {
                    (bmin, bmax)
                } else {
                    (Vec3::splat(-0.5), Vec3::splat(0.5))
                };
                match ac.collider_type {
                    AnalyticColliderType::None => {}
                    AnalyticColliderType::Box => {
                        self.shell_collision
                            .append_analytic_box(owner, ac_world, mn, mx, material);
                    }
                    AnalyticColliderType::Sphere => {
                        let r = if has_bounds {
                            0.5 * (mx - mn).max_element()
                        } else {
                            0.5
                        };
                        self.shell_collision
                            .append_analytic_sphere(owner, ac_world, r, material);
                    }
                    AnalyticColliderType::Cylinder => {
                        let (r, hh) = if has_bounds {
                            let ext = 0.5 * (mx - mn);
                            (ext.x.max(ext.z), ext.y)
                        } else {
                            (0.5, 0.5)
                        };
                        self.shell_collision
                            .append_analytic_cylinder(owner, ac_world, r, hh, material);
                    }
                    AnalyticColliderType::Plane => {
                        let (hx, hy) = if has_bounds {
                            let ext = 0.5 * (mx - mn);
                            (ext.x, ext.y)
                        } else {
                            (0.5, 0.5)
                        };
                        self.shell_collision.append_analytic_plane(
                            owner,
                            ac_world,
                            [hx, hy],
                            material,
                            false,
                        );
                    }
                }
            }
            ModelCollisionType::None => {}
        }
    }

    fn add_collision_box(
        &mut self,
        cb: &CollisionBoxInstanceObject,
        owner: SceneOwner,
        world: Mat4,
    ) {
        if !cb.parent_data.enabled {
            return;
        }
        let mat_id = cb.collision_attributes.material_id;
        let mat_mask = cb.collision_attributes.material_mask;
        match cb.parent_data.trigger_box_shape {
            TriggerBoxShape::None => {}
            TriggerBoxShape::Box => {
                self.shell_collision.append_analytic_box(
                    owner,
                    world,
                    Vec3::splat(-1.0),
                    Vec3::splat(1.0),
                    mat_id,
                );
            }
            TriggerBoxShape::Sphere => {
                self.shell_collision
                    .append_analytic_sphere(owner, world, 1.0, mat_id);
            }
            TriggerBoxShape::Cylinder => {
                self.shell_collision
                    .append_analytic_cylinder(owner, world, 1.0, 1.0, mat_id);
            }
            TriggerBoxShape::Plane => {
                self.shell_collision
                    .append_analytic_plane(owner, world, [1.0, 1.0], mat_id, false);
            }
            TriggerBoxShape::PlaneTwoSided => {
                self.shell_collision
                    .append_analytic_plane(owner, world, [1.0, 1.0], mat_id, true);
            }
            TriggerBoxShape::Mesh => {
                if !cb.collision_asset_path.value.is_empty()
                    && let Some(pcb) = self.assets.load_pcb(&cb.collision_asset_path.value)
                {
                    self.shell_collision
                        .append_pcb_owned(owner, &pcb, world, mat_id, mat_mask);
                }
            }
        }
    }

    fn bg_material_overrides(
        &mut self,
        mdl_path: &str,
        meta: &crate::scene::MdlQuickMeta,
        ctx: &LayerContext<'_>,
        material_item_key: u16,
    ) -> HashMap<usize, String> {
        let depth = ctx.inherited.depth;
        let action = ctx.action;
        let fixtures = ctx.fixtures;
        let path_action = if depth == 0
            && let Some(fix) = fixtures
        {
            classify_interior_bgpart_path(self.assets, mdl_path, fix)
        } else {
            None
        };
        let eff_action = path_action.as_ref().unwrap_or(action);

        let mut material_overrides = HashMap::new();
        match eff_action {
            LayerAction::OverrideBgChangeMtrl(mtrl_path) => {
                let slot = meta.bg_change_material_index as usize;
                if slot < meta.material_count {
                    material_overrides.insert(slot, mtrl_path.clone());
                }
            }
            LayerAction::None | LayerAction::ReplaceChandelierSgb(_) => {}
        }

        if material_item_key != 0 && material_overrides.is_empty() {
            let slot = meta.bg_change_material_index as usize;
            if let Some(default_mtrl) = meta.material_paths.get(slot)
                && let Some(resolved) = self
                    .assets
                    .resolve_custom_material(default_mtrl, material_item_key)
            {
                material_overrides.insert(slot, resolved);
            } else {
                for (idx, default_mtrl) in meta.material_paths.iter().enumerate() {
                    if let Some(resolved) = self
                        .assets
                        .resolve_custom_material(default_mtrl, material_item_key)
                    {
                        material_overrides.insert(idx, resolved);
                        break;
                    }
                }
            }
        }

        material_overrides
    }

    pub(super) fn add_light(
        &mut self,
        obj: &InstanceObject,
        light: &LightInstanceObject,
        ctx: &LayerContext<'_>,
        node: ObjectAnimation<'_>,
    ) -> Result<()> {
        let InheritanceContext {
            parent_world,
            is_furniture,
            owner_furniture_id,
            is_chandelier,
            ..
        } = ctx.inherited;
        let LayerContext {
            post_color_flags, ..
        } = *ctx;
        let ObjectAnimation {
            static_world,
            sgb_initial,
            step_base_vis,
            in_chain,
            eff_root_world,
            child_chain_owned,
            has_vis_track,
            has_light_track,
            init_ctx,
            anim_seed,
            ..
        } = node;
        let base_light_active = sgb_initial
            .and_then(|s| s.light_active.get(&obj.instance_id).copied())
            .unwrap_or(true);
        if (!step_base_vis && !has_vis_track) || (!base_light_active && !has_light_track) {
            return Ok(());
        }
        let (eval_world, eval_light, eval_vis, eval_color_ov, eval_scalar, eval_is_scalar) =
            if in_chain {
                let ev = eval_anim_chain(
                    eff_root_world.unwrap_or(parent_world),
                    &child_chain_owned,
                    init_ctx,
                    true,
                    base_light_active,
                    true,
                );
                (
                    ev.world,
                    ev.light_active,
                    ev.visible,
                    ev.light_color_override,
                    ev.light_color_scalar_mul,
                    ev.light_color_is_scalar,
                )
            } else {
                (
                    static_world,
                    base_light_active,
                    step_base_vis,
                    None,
                    1.0,
                    false,
                )
            };
        let post_color = post_color_flags
            .get(&obj.instance_id)
            .copied()
            .unwrap_or([0; 4]);
        let Some(root) = checked_effect_root(ctx, obj, eval_world, eff_root_world) else {
            return Ok(());
        };
        if let Some(mut sl) = convert_light(
            light,
            eval_world,
            is_furniture,
            owner_furniture_id,
            is_chandelier,
            post_color,
        ) {
            sl.owner = ctx.inherited.owner;
            sl.editor_hidden = ctx.inherited.editor_hidden;
            sl.clip_bounds = self
                .light_clips
                .as_ref()
                .bounds(ctx.inherited.layout_key_for(obj.instance_id));
            sl.base_visible = step_base_vis;
            sl.base_light_active = base_light_active;
            sl.visible = eval_light && eval_vis && !ctx.inherited.editor_hidden;
            sl.anim_seed = anim_seed;
            sl.root_world = root;
            sl.anim_chain = child_chain_owned;
            if let Some(ov) = eval_color_ov
                && ov[3] > 0.0
            {
                if eval_is_scalar {
                    sl.color_linear = [
                        sl.base_color_linear[0] * eval_scalar,
                        sl.base_color_linear[1] * eval_scalar,
                        sl.base_color_linear[2] * eval_scalar,
                    ];
                } else {
                    sl.color_linear = [ov[0], ov[1], ov[2]];
                }
            }
            self.point_lights.push(sl);
        }
        Ok(())
    }

    pub(super) fn add_vfx(
        &mut self,
        obj: &InstanceObject,
        vfx: &VfxInstanceObject,
        ctx: &LayerContext<'_>,
        node: ObjectAnimation<'_>,
    ) -> Result<()> {
        let InheritanceContext {
            parent_world,
            is_furniture,
            is_chandelier,
            ..
        } = ctx.inherited;
        let ObjectAnimation {
            static_world,
            sgb_initial,
            step_base_vis,
            in_chain,
            eff_root_world,
            child_chain_owned,
            has_vis_track,
            has_vfx_track,
            init_ctx,
            anim_seed,
            ..
        } = node;
        let base_vfx_active = sgb_initial
            .and_then(|s| s.vfx_active.get(&obj.instance_id).copied())
            .unwrap_or(vfx.active);
        if (!step_base_vis && !has_vis_track) || (!base_vfx_active && !has_vfx_track) {
            return Ok(());
        }
        let (eval_world, eval_vis, eval_vfx_active) = if in_chain {
            let ev = eval_anim_chain(
                eff_root_world.unwrap_or(parent_world),
                &child_chain_owned,
                init_ctx,
                true,
                true,
                base_vfx_active,
            );
            (ev.world, ev.visible, ev.vfx_active)
        } else {
            (static_world, step_base_vis, base_vfx_active)
        };
        let eval_active = eval_vis && eval_vfx_active;
        if !eval_active && !has_vis_track && !has_vfx_track {
            return Ok(());
        }
        let raw_path = vfx.asset_path.value.as_str();
        if !raw_path.is_empty() {
            let Some(root) = checked_effect_root(ctx, obj, eval_world, eff_root_world) else {
                return Ok(());
            };
            let pos = (eval_world * Vec4::W).truncate();
            let tint = if vfx.color.red == 0
                && vfx.color.green == 0
                && vfx.color.blue == 0
                && vfx.color.alpha == 0
            {
                [1.0, 1.0, 1.0, 1.0]
            } else {
                // Keep sqrt (gamma-2) authoring space to match retail apricot_* inputs.
                [
                    f32::from(vfx.color.red) / 255.0,
                    f32::from(vfx.color.green) / 255.0,
                    f32::from(vfx.color.blue) / 255.0,
                    (f32::from(vfx.color.alpha) / 255.0).clamp(0.25, 1.0),
                ]
            };
            let vfx_hidden = ctx.inherited.editor_hidden || ctx.inherited.vfx_disabled;
            self.vfx_instances.push(VfxInstance {
                asset_path: normalize_path(raw_path),
                world: eval_world,
                root_world: root,
                position: pos,
                tint,
                from_furniture: is_furniture,
                owner: ctx.inherited.owner,
                is_chandelier,
                base_visible: step_base_vis,
                base_vfx_active,
                visible: eval_active && !vfx_hidden,
                editor_hidden: vfx_hidden,
                anim_seed,
                anim_chain: child_chain_owned,
            });
        }
        Ok(())
    }
}
