use anyhow::Result;
use glam::{Mat4, Vec3};
use physis::layer::{
    ColourState, InstanceObject, RotationState, SharedGroupInstance, TransformState,
};

use super::SceneBuilder;
use super::animation::ObjectAnimation;
use super::context::{ChildControllerMask, InheritanceContext, LayerContext};
use super::hook::{SgbBuildHook, SharedGroupHookInput};
use crate::assets::normalize_path;

impl SceneBuilder<'_> {
    pub(super) fn add_shared_group(
        &mut self,
        obj: &InstanceObject,
        sg: &SharedGroupInstance,
        ctx: &LayerContext<'_>,
        node: ObjectAnimation<'_>,
        hook: &mut dyn SgbBuildHook,
    ) -> Result<()> {
        let InheritanceContext {
            depth, tag_prefix, ..
        } = ctx.inherited;
        let LayerContext {
            layer_policy,
            child_sg_overrides,
            ..
        } = *ctx;
        let ObjectAnimation {
            static_world,
            step_base_vis,
            has_move_path,
            eff_root_world,
            mut child_chain_owned,
            has_vis_track,
            ..
        } = node;
        if !step_base_vis && !has_vis_track {
            return Ok(());
        }
        let raw_sgb = normalize_path(&sg.asset_path.value);
        let mut sg_world = static_world;
        let initial_sgb = match layer_policy.shared_group_override.as_deref() {
            Some(ov) if depth == 0 => ov.to_owned(),
            _ => raw_sgb.clone(),
        };
        let Some(decision) = hook.resolve_shared_group(
            self.assets,
            SharedGroupHookInput {
                raw_sgb: &raw_sgb,
                initial_sgb,
                depth,
                inherited_owner: ctx.inherited.owner,
                inherited_stain_id: ctx.inherited.stain_id,
                inherited_default_stain_id: ctx.inherited.default_stain_id,
                is_chandelier: ctx.inherited.is_chandelier,
                has_move_path,
                obj,
                world: sg_world,
                tag_prefix,
                child_sg_overrides,
            },
        ) else {
            return Ok(());
        };
        if let Some(mount) = decision.record_mount {
            self.mounts.push(mount);
        }
        if let Some(marker_offset) = decision.local_offset
            && marker_offset.length_squared() > 1e-6
        {
            sg_world *= Mat4::from_translation(marker_offset);
            if let Some(last) = child_chain_owned.last_mut() {
                last.base_pos = (Vec3::from(last.base_pos) + marker_offset).to_array();
            }
        }
        if decision.target_sgb.is_empty() {
            return Ok(());
        }
        let child_tag = if obj.name.value.is_empty() {
            tag_prefix.to_string()
        } else {
            format!("{}:{}", tag_prefix, obj.name.value)
        };
        let nested_overrides = child_sg_overrides.get(&obj.instance_id).cloned();
        let forced_sub_id = ctx
            .timelines
            .and_then(|t| t.initial.child_sub_id.get(&obj.instance_id).copied());
        let child_ctrl_mask = ChildControllerMask {
            allow_rotation: sg.initial_rotation_state != RotationState::Stopped,
            allow_transform: sg.initial_transform_state != TransformState::Stop,
            allow_color: sg.initial_color_state != ColourState::Stop,
        };
        if self
            .instantiate_sgb(
                &decision.target_sgb,
                InheritanceContext {
                    parent_world: sg_world,
                    layout_key: ctx.inherited.layout_key_for(obj.instance_id),
                    stain_id: decision.stain_id,
                    default_stain_id: decision.default_stain_id,
                    owner: decision.owner,
                    tag_prefix: &child_tag,
                    depth: depth + 1,
                    parent_anim_chain: &child_chain_owned,
                    parent_root_world: eff_root_world,
                    ctrl_mask: child_ctrl_mask,
                    forced_sub_id,
                    ..ctx.inherited
                },
                nested_overrides.as_ref(),
                hook,
            )
            .is_err()
        {
            self.skipped_groups += 1;
        }
        Ok(())
    }
}
