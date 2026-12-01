use glam::{Affine3A, Mat4};
use physis::layer::{InstanceObject, LayerEntryData};

use super::context::{InheritanceContext, LayerContext, path_total_len};
use super::hook::SgbBuildHook;
use crate::assets::normalize_path;
use crate::scene::sgb::{MovePathTrack, SgbInitialState};
use crate::scene::{AnimChainStep, AnimEvalContext};

pub(super) struct ObjectAnimation<'a> {
    pub(super) static_world: Mat4,
    pub(super) sgb_initial: Option<&'a SgbInitialState>,
    pub(super) step_base_vis: bool,
    pub(super) in_chain: bool,
    pub(super) has_move_path: bool,
    pub(super) eff_root_world: Option<Mat4>,
    pub(super) child_chain_owned: Vec<AnimChainStep>,
    pub(super) has_vis_track: bool,
    pub(super) has_light_track: bool,
    pub(super) has_vfx_track: bool,
    pub(super) init_ctx: AnimEvalContext,
    pub(super) anim_seed: u64,
}

impl<'a> ObjectAnimation<'a> {
    pub(super) fn for_instance(
        obj: &InstanceObject,
        ctx: &LayerContext<'a>,
        hook: &dyn SgbBuildHook,
    ) -> Self {
        let InheritanceContext {
            parent_world,
            depth,
            parent_root_world,
            parent_anim_chain,
            ctrl_mask,
            owner_furniture_id,
            ..
        } = ctx.inherited;
        let LayerContext {
            timelines,
            member_overrides,
            ..
        } = *ctx;
        let local = Mat4::from(Affine3A::from(obj.transform));
        let static_world = parent_world * local;
        let sgb_initial = timelines.map(|t| &t.initial);
        let vis_override = sgb_initial
            .and_then(|s| s.visibility.get(&obj.instance_id).copied())
            .or_else(|| member_overrides.and_then(|m| m.get(&obj.instance_id).copied()));
        let node_track = timelines.and_then(|t| t.tracks.get(&obj.instance_id));

        let step_base_vis = match &obj.data {
            LayerEntryData::BgPart(bg) => vis_override.unwrap_or(bg.visible),
            _ => vis_override != Some(false),
        };
        let anim_seed = ((u64::from(owner_furniture_id.unwrap_or(0))) << 32)
            ^ u64::from(obj.instance_id)
            ^ ((depth as u64).wrapping_mul(0x9E37_79B9));

        let node_tmfc_tracks = node_track
            .map(|nt| nt.tmfc_tracks.clone())
            .unwrap_or_default();
        let filtered_xform_ctrl = if ctrl_mask.allow_transform {
            node_track.and_then(|nt| nt.transform_ctrl)
        } else {
            None
        };
        let filtered_rot_ctrl = if ctrl_mask.allow_rotation {
            node_track.and_then(|nt| nt.rotation_ctrl)
        } else {
            None
        };
        let node_clock = node_track.and_then(|nt| nt.clock_hand);
        let filtered_color_ctrl = if ctrl_mask.allow_color {
            node_track.and_then(|nt| nt.color_ctrl)
        } else {
            None
        };
        let node_emissive = node_track.and_then(|nt| nt.emissive.clone());
        let node_light_active = node_track.and_then(|nt| nt.light_active.clone());
        let node_visibility = node_track.and_then(|nt| nt.visibility.clone());
        let node_vfx_active = node_track.and_then(|nt| nt.vfx_active.clone());

        let node_door_open = if matches!(obj.data, LayerEntryData::BgPart(_)) {
            node_track.and_then(|nt| nt.door_open)
        } else {
            None
        };

        let node_move_path = bound_move_path(obj, ctx, hook);

        let step_has_anim = !node_tmfc_tracks.is_empty()
            || filtered_xform_ctrl.is_some()
            || filtered_rot_ctrl.is_some()
            || node_clock.is_some()
            || filtered_color_ctrl.is_some()
            || node_door_open.is_some()
            || node_move_path.is_some()
            || node_emissive.is_some()
            || node_light_active.is_some()
            || node_visibility.is_some()
            || node_vfx_active.is_some();

        let in_chain = !parent_anim_chain.is_empty() || step_has_anim;
        let has_move_path = node_move_path.is_some();
        let (eff_root_world, child_chain_owned): (Option<Mat4>, Vec<AnimChainStep>) = if in_chain {
            let root = parent_root_world.unwrap_or(parent_world);
            let mut chain = parent_anim_chain.to_vec();
            chain.push(AnimChainStep {
                base_pos: obj.transform.translation,
                base_rot: obj.transform.rotation,
                base_scale: obj.transform.scale,
                base_visible: step_base_vis,
                tmfc_tracks: node_tmfc_tracks,
                transform_ctrl: filtered_xform_ctrl,
                rotation_ctrl: filtered_rot_ctrl,
                clock_hand: node_clock,
                color_ctrl: filtered_color_ctrl,
                door_open: node_door_open,
                move_path: node_move_path,
                emissive: node_emissive,
                light_active: node_light_active,
                visibility: node_visibility,
                vfx_active: node_vfx_active,
            });
            (Some(root), chain)
        } else {
            (None, Vec::new())
        };
        let has_vis_track = child_chain_owned.iter().any(|s| s.visibility.is_some());
        let has_light_track = child_chain_owned.iter().any(|s| s.light_active.is_some());
        let has_vfx_track = child_chain_owned.iter().any(|s| s.vfx_active.is_some());
        let init_ctx = AnimEvalContext {
            time_sec: 0.0,
            eorzea_hour: 12.0,
            seed: anim_seed,
        };

        Self {
            static_world,
            sgb_initial,
            step_base_vis,
            in_chain,
            has_move_path,
            eff_root_world,
            child_chain_owned,
            has_vis_track,
            has_light_track,
            has_vfx_track,
            init_ctx,
            anim_seed,
        }
    }
}

fn bound_move_path(
    obj: &InstanceObject,
    ctx: &LayerContext<'_>,
    hook: &dyn SgbBuildHook,
) -> Option<MovePathTrack> {
    let client_paths = ctx.client_paths;
    let depth = ctx.inherited.depth;
    if let LayerEntryData::SharedGroup(sg) = &obj.data {
        let mp = &sg.move_path_settings;
        if mp.mode as i32 == 1 && mp.auto_play && sg.bound_client_path_instance_id != 0 {
            let raw_sgb_lower = normalize_path(&sg.asset_path.value);
            let direct_pts = client_paths.by_id.get(&sg.bound_client_path_instance_id);
            let resolved_pts = if let Some(pts) = direct_pts
                && path_total_len(pts) > 1e-3
            {
                Some(pts.clone())
            } else if let Some(fallback_idx) = hook.fallback_move_path_index(depth, &raw_sgb_lower)
                && let Some(fallback_pts) = client_paths.multi_point.get(fallback_idx)
            {
                Some(fallback_pts.clone())
            } else {
                None
            };
            resolved_pts.map(|points| MovePathTrack {
                points,
                duration_sec: f32::from(mp.time).max(1.0),
                loop_anim: mp.loop_animation,
                reverse: mp.reverse,
                rotation_mode: (mp.rotation as i32).clamp(0, 2) as u8,
                vertical_swing_range: mp.vertical_swing_range,
                horizontal_swing_range: mp.horizontal_swing_range,
                swing_move_speed_range: mp.swing_move_speed_range,
                swing_rotation: mp.swing_rotation,
                swing_rotation_speed_range: mp.swing_rotation_speed_range,
            })
        } else {
            None
        }
    } else {
        None
    }
}
