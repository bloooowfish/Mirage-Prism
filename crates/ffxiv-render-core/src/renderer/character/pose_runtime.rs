//! Per-frame character pose evaluation and `.pap` resident / `ActionTimeline` clip resolution.
//! Kept separate from `character/mod.rs` to keep runtime lifecycle and animation evaluation compact.

use std::collections::HashMap;
use std::sync::Arc;

use glam::{Mat4, Vec3};

use super::LiveCharacterActor;
use super::resources::CharaSystemResources;
use crate::assets::GameAssets;
use crate::assets::anim::pap::PapFile;
use crate::assets::anim::sklb::SkeletonAsset;
use crate::renderer::Renderer;
use crate::scene::character::pose::{
    PoseScratch, appearance_base_char_id, base_sklb_path_for_char_id, evaluate_clip_pose,
    resolve_anim_candidates, wrap_loop_time,
};
use crate::scene::character::rig::CharacterRig;
use crate::scene::character::spec::{CharacterAnimSpec, CharacterAppearanceSpec, CharacterBounds};

#[derive(Clone)]
pub(in crate::renderer::character) struct ResolvedCharaClip {
    pub(in crate::renderer::character) pap: Arc<PapFile>,
    pub(in crate::renderer::character) clip_index: usize,
    pub(in crate::renderer::character) pap_char_id: u32,
    pub(in crate::renderer::character) src_skeleton: Option<SkeletonAsset>,
}

fn select_clip_index(pap: &PapFile, clip_name: Option<&str>) -> Option<usize> {
    let chosen = pap.select_resident_idle_clip(clip_name)?;
    let ptr = std::ptr::from_ref(chosen);
    pap.clips.iter().position(|c| std::ptr::eq(c, ptr))
}

fn load_retarget_source_skeleton(
    assets: &mut GameAssets,
    res: &mut CharaSystemResources,
    appearance: &CharacterAppearanceSpec,
    pap_char_id: u32,
) -> Option<SkeletonAsset> {
    if pap_char_id == appearance_base_char_id(appearance) {
        return None;
    }
    let sklb_path = base_sklb_path_for_char_id(pap_char_id)?;
    res.get_or_load_skeleton(assets, &sklb_path).ok()
}

pub(in crate::renderer::character) fn resolve_actor_clip(
    assets: &mut GameAssets,
    res: &mut CharaSystemResources,
    appearance: &CharacterAppearanceSpec,
    anim: &CharacterAnimSpec,
) -> Option<ResolvedCharaClip> {
    let (explicit_path, timeline_key, clip_name) = match anim {
        CharacterAnimSpec::BindPose => return None,
        CharacterAnimSpec::LoopClip {
            pap_path,
            timeline_key,
            clip_name,
            ..
        }
        | CharacterAnimSpec::SampleAt {
            pap_path,
            timeline_key,
            clip_name,
            ..
        } => (
            pap_path.as_deref(),
            timeline_key.as_deref(),
            clip_name.as_deref(),
        ),
    };
    if let Some(path) = explicit_path.filter(|s| !s.is_empty()) {
        let pap = res.get_or_load_pap(assets, path)?;
        let clip_index = select_clip_index(&pap, clip_name)?;
        let pap_char_id = pap.source_char_id();
        let src_skeleton = load_retarget_source_skeleton(assets, res, appearance, pap_char_id);
        return Some(ResolvedCharaClip {
            pap,
            clip_index,
            pap_char_id,
            src_skeleton,
        });
    }
    let candidates = res
        .plt
        .as_ref()
        .map(|plt| resolve_anim_candidates(appearance, timeline_key, plt))
        .unwrap_or_default();
    for cand in candidates {
        let Some(pap) = res.get_or_load_pap(assets, &cand) else {
            continue;
        };
        if let Some(clip_index) = select_clip_index(&pap, clip_name) {
            let pap_char_id = pap.source_char_id();
            let src_skeleton = load_retarget_source_skeleton(assets, res, appearance, pap_char_id);
            return Some(ResolvedCharaClip {
                pap,
                clip_index,
                pap_char_id,
                src_skeleton,
            });
        }
    }
    None
}

pub(in crate::renderer::character) fn sync_skin_map_no_alloc(
    dst: &mut HashMap<String, Mat4>,
    src: &HashMap<String, Mat4>,
) {
    if dst.len() == src.len() && dst.keys().all(|k| src.contains_key(k)) {
        for (k, v) in dst.iter_mut() {
            if let Some(&m) = src.get(k) {
                *v = m;
            }
        }
    } else {
        dst.clear();
        dst.reserve(src.len());
        for (k, &m) in src {
            dst.insert(k.clone(), m);
        }
    }
}

fn n_hara_model_shift(rig: &CharacterRig, skin_map: &HashMap<String, Mat4>) -> Vec3 {
    let Some(&idx) = rig.base.bone_name_to_index.get("n_hara") else {
        return Vec3::ZERO;
    };
    let Some(skin) = skin_map.get("n_hara") else {
        return Vec3::ZERO;
    };
    let bind_pos = rig.base.bones[idx].model_bind.w_axis.truncate();
    let shift = skin.transform_point3(bind_pos) - bind_pos;
    if shift.is_finite() { shift } else { Vec3::ZERO }
}

fn evaluate_actor_pose(
    actor: &mut LiveCharacterActor,
    anim_time_sec: f32,
    reset_vel: bool,
    scratch: &mut PoseScratch,
) -> Option<((Vec3, Vec3), (Vec3, Vec3))> {
    let snap_prev = !actor.pose_initialized || reset_vel || actor.teleported_this_frame;
    let Some(resolved) = actor.resolved_clip.as_ref() else {
        if snap_prev {
            sync_skin_map_no_alloc(&mut actor.prev_bone_skin_map, &actor.bone_skin_map);
            actor.pose_initialized = true;
            actor.teleported_this_frame = false;
        }
        return None;
    };
    let clip = resolved.pap.clips.get(resolved.clip_index)?;
    let sample_t = match actor.anim {
        CharacterAnimSpec::BindPose => return None,
        CharacterAnimSpec::LoopClip {
            speed,
            phase_offset_sec,
            ..
        } => wrap_loop_time(anim_time_sec, speed, phase_offset_sec, clip.spline.duration),
        CharacterAnimSpec::SampleAt { time_sec, .. } => {
            if time_sec.is_finite() {
                time_sec.clamp(0.0, clip.spline.duration.max(0.0))
            } else {
                0.0
            }
        }
    };

    if actor.pose_initialized
        && actor
            .last_eval_sample_time
            .is_some_and(|prev| (prev - sample_t).abs() < 1e-6)
    {
        sync_skin_map_no_alloc(&mut actor.prev_bone_skin_map, &actor.bone_skin_map);
        actor.teleported_this_frame = false;
        return None;
    }

    let prev_world_aabb = actor.bounds.world_aabb;
    if !snap_prev {
        std::mem::swap(&mut actor.prev_bone_skin_map, &mut actor.bone_skin_map);
    }
    evaluate_clip_pose(
        &actor.rig,
        resolved.pap_char_id,
        resolved.src_skeleton.as_ref(),
        clip,
        sample_t,
        scratch,
    );
    sync_skin_map_no_alloc(&mut actor.bone_skin_map, &scratch.skin_map);
    if snap_prev {
        sync_skin_map_no_alloc(&mut actor.prev_bone_skin_map, &actor.bone_skin_map);
    }

    let shift = n_hara_model_shift(&actor.rig, &actor.bone_skin_map);
    let (bmin, bmax) = actor.bind_local_aabb;
    let anim_min = bmin.min(bmin + shift);
    let anim_max = bmax.max(bmax + shift);
    actor.bounds = CharacterBounds::from_local_aabb(anim_min, anim_max, actor.scaled_world());
    actor.last_eval_sample_time = Some(sample_t);
    actor.pose_initialized = true;
    actor.teleported_this_frame = false;
    Some((prev_world_aabb, actor.bounds.world_aabb))
}

impl Renderer {
    /// Evaluates active animated characters once per frame using a shared zero-alloc `PoseScratch`
    /// before local shadow baking, G-Buffer, directional shadow, and glass passes.
    /// Zero work when `self.scene_gpu.characters` is `None`.
    pub(in crate::renderer) fn evaluate_character_poses(
        &mut self,
        anim_time_sec: f32,
        reset_vel: bool,
    ) {
        let Some(rt) = self.scene_gpu.characters.as_mut() else {
            return;
        };
        let mut any_shadow_pose_changed = false;
        for actor in &mut rt.actors {
            if !actor.visible {
                continue;
            }
            if let Some((prev_aabb, next_aabb)) =
                evaluate_actor_pose(actor, anim_time_sec, reset_vel, &mut rt.pose_scratch)
                && actor.cast_shadows
            {
                self.scene_gpu
                    .shadow_changes
                    .caster(None, Some(prev_aabb), Some(next_aabb));
                any_shadow_pose_changed = true;
            }
        }
        if any_shadow_pose_changed {
            self.scene_gpu.anim_motion_epoch = self.scene_gpu.anim_motion_epoch.wrapping_add(1);
        }
    }
}
