use super::animation::ObjectAnimation;
use super::context::{
    ChildControllerMask, InheritanceContext, ItemCustomContext, LayerAction, LayerContext,
};
use super::{SceneBuilder, fallback_fish_offset};
use crate::assets::normalize_path;
use crate::scene::FixtureMount;
use crate::scene::ids::{FixtureSlot, SceneOwner};
use anyhow::Result;
use glam::{Mat4, Vec3};
use physis::layer::{ColourState, InstanceObject, RotationState, TransformState};

use physis::layer::SharedGroupInstance;
impl SceneBuilder<'_> {
    pub(super) fn add_shared_group(
        &mut self,
        obj: &InstanceObject,
        sg: &SharedGroupInstance,
        ctx: &LayerContext<'_>,
        node: ObjectAnimation<'_>,
        custom: &mut ItemCustomContext,
    ) -> Result<()> {
        let InheritanceContext {
            depth, tag_prefix, ..
        } = ctx.inherited;
        let LayerContext {
            action,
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
        let initial_sgb = match action {
            LayerAction::ReplaceChandelierSgb(ov) if depth == 0 => ov.clone(),
            _ => raw_sgb.clone(),
        };
        let (mut target_sgb, sg_stain_id, sg_owner, sg_default_stain_id) =
            self.resolve_fixture_mount(&raw_sgb, initial_sgb, ctx, obj, sg_world);

        if depth == 0
            && let Some(aq) = &mut custom.aquarium
        {
            if target_sgb.contains("/aqa/") && aq.trim_id > 0 {
                if let Some(rep) = self
                    .assets
                    .resolve_aquarium_trim_sgb(&target_sgb, aq.trim_id)
                {
                    target_sgb = rep;
                }
            } else if target_sgb.contains("/wat/") && aq.water_id > 0 {
                if let Some(rep) = self
                    .assets
                    .resolve_aquarium_water_sgb(&target_sgb, aq.water_id)
                {
                    target_sgb = rep;
                }
            } else if target_sgb.contains("/gyo/") && !aq.fish_ids.is_empty() {
                let slot_idx = aq.fish_cursor;
                aq.fish_cursor += 1;
                let fish_id = aq.fish_ids.get(slot_idx).copied().unwrap_or(0);
                if fish_id == 0 {
                    return Ok(());
                }
                let Some(rep) = self.assets.resolve_aquarium_fish_sgb(fish_id) else {
                    return Ok(());
                };
                let local_pos = Vec3::from(obj.transform.translation);
                if !has_move_path && local_pos.length_squared() < 1e-6 {
                    let marker_offset = aq
                        .fish_markers
                        .get(slot_idx)
                        .copied()
                        .unwrap_or_else(|| fallback_fish_offset(&target_sgb, slot_idx));
                    if marker_offset.length_squared() > 1e-6 {
                        sg_world *= Mat4::from_translation(marker_offset);
                        if let Some(last) = child_chain_owned.last_mut() {
                            last.base_pos = (Vec3::from(last.base_pos) + marker_offset).to_array();
                        }
                    }
                }
                target_sgb = rep;
            }
        } else if custom.material_item_key != 0
            && target_sgb.contains("0000")
            && let Some(rep) = self
                .assets
                .resolve_custom_sgb(&target_sgb, custom.material_item_key)
        {
            target_sgb = rep;
        }

        if target_sgb.is_empty() {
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
                &target_sgb,
                custom,
                InheritanceContext {
                    parent_world: sg_world,
                    layout_key: ctx.inherited.layout_key_for(obj.instance_id),
                    stain_id: sg_stain_id,
                    default_stain_id: sg_default_stain_id,
                    owner: sg_owner,
                    tag_prefix: &child_tag,
                    depth: depth + 1,
                    parent_anim_chain: &child_chain_owned,
                    parent_root_world: eff_root_world,
                    ctrl_mask: child_ctrl_mask,
                    forced_sub_id,
                    ..ctx.inherited
                },
                nested_overrides.as_ref(),
            )
            .is_err()
        {
            self.skipped_groups += 1;
        }
        Ok(())
    }

    fn resolve_fixture_mount(
        &mut self,
        raw_sgb: &str,
        selected: String,
        ctx: &LayerContext<'_>,
        obj: &InstanceObject,
        world: Mat4,
    ) -> (String, u8, SceneOwner, u8) {
        let mut owner = ctx.inherited.owner;
        let mut default_stain_id = ctx.inherited.default_stain_id;
        let Some(fix) = ctx.fixtures else {
            return (selected, ctx.inherited.stain_id, owner, default_stain_id);
        };
        if ctx.inherited.depth != 0 {
            return (selected, ctx.inherited.stain_id, owner, default_stain_id);
        }

        let (target_sgb, sg_stain_id, fixture_kind) =
            self.fixture_sgb(raw_sgb, selected, ctx.inherited.stain_id, fix);

        let mount_info = if let Some((slot, is_door_back)) = fixture_kind {
            Some((slot, false, is_door_back))
        } else if ctx.inherited.is_chandelier
            && let SceneOwner::Fixture(slot) = ctx.inherited.owner
        {
            Some((slot, true, false))
        } else {
            None
        };

        if let Some((slot, is_chandelier, is_door_back)) = mount_info {
            owner = SceneOwner::Fixture(slot);
            default_stain_id = 0;
            if !raw_sgb.is_empty() {
                self.fixture_mounts.push(FixtureMount {
                    slot,
                    world,
                    default_sgb: raw_sgb.to_owned(),
                    is_chandelier,
                    is_door_back,
                    layer_name: ctx.inherited.tag_prefix.to_owned(),
                    layout_instance_id: Some(obj.instance_id),
                    member_overrides: ctx.child_sg_overrides.get(&obj.instance_id).cloned(),
                });
            }
        }
        (target_sgb, sg_stain_id, owner, default_stain_id)
    }

    fn fixture_sgb(
        &mut self,
        raw_sgb: &str,
        selected: String,
        stain: u8,
        fix: &crate::db::StoredHouseInterior,
    ) -> (String, u8, Option<(FixtureSlot, bool)>) {
        let (replacement, fixture_stain, slot_info) = if raw_sgb.contains("_ci_wid") {
            let model = (fix.window_style > 0)
                .then(|| self.assets.interior_window_sgb(fix.window_style.into()))
                .flatten();
            (
                model,
                fix.window_stain,
                (FixtureSlot::InteriorWindow, false),
            )
        } else if raw_sgb.contains("_ci_dor") {
            let model = (fix.door_style > 0)
                .then(|| self.assets.interior_door_sgb(fix.door_style.into()))
                .flatten();
            (model, fix.door_stain, (FixtureSlot::InteriorDoor, false))
        } else if raw_sgb.contains("_cb_dor") {
            let model = (fix.door_style > 0)
                .then(|| self.assets.interior_door_back_sgb(fix.door_style.into()))
                .flatten();
            (model, fix.door_stain, (FixtureSlot::InteriorDoor, true))
        } else {
            return (selected, stain, None);
        };
        (
            replacement.unwrap_or(selected),
            // 0 clears the override, revealing the SGB default; 0xff leaves the dye unchanged.
            if fixture_stain == u8::MAX {
                stain
            } else {
                fixture_stain
            },
            Some(slot_info),
        )
    }
}
