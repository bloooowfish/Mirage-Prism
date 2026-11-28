use std::collections::HashMap;

use glam::{Mat4, Quat};

use crate::assets::anim::pap::{BoundPapClip, PapModelType};
use crate::assets::anim::plt::PapLoadTable;
use crate::assets::anim::sklb::{BoneTrs, SkeletonAsset, SkeletonMapper};
use crate::assets::chara::paths::human_race_code;
use crate::scene::character::rig::CharacterRig;
use crate::scene::character::spec::CharacterAppearanceSpec;
use crate::scene::character::spline_eval::sample_spline_clip;

/// Reusable scratch buffers for zero-allocation steady-state animation evaluation.
#[derive(Clone, Debug, Default)]
pub struct PoseScratch {
    pub sampled_tracks: Vec<BoneTrs>,
    pub local_trs: Vec<BoneTrs>,
    pub local_mats: Vec<Mat4>,
    pub skin_map: HashMap<String, Mat4>,
    mapper_lut: Vec<Option<usize>>,
    src_local_trs: Vec<BoneTrs>,
    src_model_rots: Vec<Option<Quat>>,
    dst_model_rots: Vec<Option<Quat>>,
    dst_mapped_src: Vec<Option<usize>>,
}

impl PoseScratch {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

/// Computes loop-wrapped clip time in `[0, duration)` (`0.0` for non-positive or non-finite duration).
#[must_use]
pub fn wrap_loop_time(elapsed_sec: f32, speed: f32, phase_offset_sec: f32, duration: f32) -> f32 {
    if !duration.is_finite() || duration <= 0.0 {
        return 0.0;
    }
    let eff_elapsed = if elapsed_sec.is_finite() {
        elapsed_sec
    } else {
        0.0
    };
    let eff_speed = if speed.is_finite() { speed } else { 1.0 };
    let eff_phase = if phase_offset_sec.is_finite() {
        phase_offset_sec
    } else {
        0.0
    };
    let raw = eff_elapsed * eff_speed + eff_phase;
    if !raw.is_finite() {
        return 0.0;
    }
    raw.rem_euclid(duration)
}

/// Evaluates `clip` at `time_sec` on `rig`, applying Havok `hkaSkeletonMapper` retargeting
/// (`aFromBTransform` model-space rotation retargeting + destination bone-length preservation +
/// `n_hara` height-ratio scaling) whenever `pap_char_id != rig.base.character_id` and
/// `src_skeleton` is provided, preserving `n_hara` translation, supporting `Normal` and `Additive`
/// blend hints, and propagating extra `.sklb` root-replacement FK into `scratch.skin_map`.
pub fn evaluate_clip_pose(
    rig: &CharacterRig,
    pap_char_id: u32,
    src_skeleton: Option<&SkeletonAsset>,
    clip: &BoundPapClip,
    time_sec: f32,
    scratch: &mut PoseScratch,
) {
    sample_spline_clip(&clip.spline, time_sec, &mut scratch.sampled_tracks);

    let base_len = rig.base.bones.len();
    scratch.local_trs.clear();
    if scratch.local_trs.capacity() < base_len {
        scratch
            .local_trs
            .reserve(base_len - scratch.local_trs.capacity());
    }
    scratch
        .local_trs
        .extend(rig.base.bones.iter().map(|b| b.local_bind_trs));

    let mapper = if pap_char_id != rig.base.character_id {
        rig.base.mapper_for_source(pap_char_id)
    } else {
        None
    };

    if let (Some(m), Some(src_skel)) = (mapper, src_skeleton) {
        apply_retargeted_mapper_pose(&rig.base, src_skel, m, clip, scratch);
    } else {
        apply_direct_or_index_mapped_pose(base_len, mapper, clip, scratch);
    }

    scratch.local_mats.clear();
    if scratch.local_mats.capacity() < base_len {
        scratch
            .local_mats
            .reserve(base_len - scratch.local_mats.capacity());
    }
    scratch
        .local_mats
        .extend(scratch.local_trs.iter().map(|trs| trs.to_mat4()));

    rig.evaluate_local_pose(&scratch.local_mats, &mut scratch.skin_map);
}

fn apply_direct_or_index_mapped_pose(
    base_len: usize,
    mapper: Option<&SkeletonMapper>,
    clip: &BoundPapClip,
    scratch: &mut PoseScratch,
) {
    if let Some(m) = mapper {
        let max_src = m
            .simple_mappings
            .iter()
            .map(|entry| usize::from(entry.bone_a))
            .max()
            .map_or(0, |v| v + 1);
        scratch.mapper_lut.clear();
        scratch.mapper_lut.resize(max_src, None);
        for entry in &m.simple_mappings {
            scratch.mapper_lut[usize::from(entry.bone_a)] = Some(usize::from(entry.bone_b));
        }
    }

    let additive = clip.blend_hint.is_additive();
    for (track_idx, &src_raw) in clip.transform_track_to_bone_indices.iter().enumerate() {
        let Some(&sampled) = scratch.sampled_tracks.get(track_idx) else {
            break;
        };
        let Ok(src_bone) = usize::try_from(src_raw) else {
            continue;
        };
        let dst_bone = if mapper.is_some() {
            let Some(mapped) = scratch.mapper_lut.get(src_bone).copied().flatten() else {
                continue;
            };
            mapped
        } else {
            src_bone
        };
        if dst_bone >= base_len {
            continue;
        }
        scratch.local_trs[dst_bone] = if additive {
            compose_additive_trs(scratch.local_trs[dst_bone], sampled)
        } else {
            sampled
        };
    }
}

/// Applies Havok `HK_RETARGETING_MAPPING` (`mappingType == 1`) from `src_skel` to `dst_skel`:
/// 1. Evaluates animated local TRS & model-space rotations on `src_skel`.
/// 2. Maps model-space bone orientations via `dst_ms_rot[b] = src_ms_rot[a] * a_from_b_rot`.
/// 3. Reconstructs target local rotations from mapped parent orientations.
/// 4. Preserves destination bone lengths (`dst_bind_t + (src_anim_t - src_bind_t) * hara_ratio`)
///    so tall skeletons (`c0501`/`c0601`/`c1001`) keep full limb stature and grounded feet while
///    keeping same-scale retargets (`m0494 <- m0405`, `c0301 <- c0101`, `c1201 <- c1101`) exact.
fn apply_retargeted_mapper_pose(
    dst_skel: &SkeletonAsset,
    src_skel: &SkeletonAsset,
    mapper: &SkeletonMapper,
    clip: &BoundPapClip,
    scratch: &mut PoseScratch,
) {
    let src_len = src_skel.bones.len();
    let dst_len = dst_skel.bones.len();

    scratch.src_local_trs.clear();
    if scratch.src_local_trs.capacity() < src_len {
        scratch
            .src_local_trs
            .reserve(src_len - scratch.src_local_trs.capacity());
    }
    scratch
        .src_local_trs
        .extend(src_skel.bones.iter().map(|b| b.local_bind_trs));

    let additive = clip.blend_hint.is_additive();
    for (track_idx, &src_raw) in clip.transform_track_to_bone_indices.iter().enumerate() {
        let Some(&sampled) = scratch.sampled_tracks.get(track_idx) else {
            break;
        };
        let Ok(src_bone) = usize::try_from(src_raw) else {
            continue;
        };
        if src_bone >= src_len {
            continue;
        }
        scratch.src_local_trs[src_bone] = if additive {
            compose_additive_trs(scratch.src_local_trs[src_bone], sampled)
        } else {
            sampled
        };
    }

    scratch.src_model_rots.clear();
    scratch.src_model_rots.resize(src_len, None);
    for i in 0..src_len {
        resolve_src_model_rot(
            i,
            src_skel,
            &scratch.src_local_trs,
            &mut scratch.src_model_rots,
            0,
        );
    }

    scratch.dst_model_rots.clear();
    scratch.dst_model_rots.resize(dst_len, None);
    for i in 0..dst_len {
        resolve_bind_model_rot(i, dst_skel, &mut scratch.dst_model_rots, 0);
    }

    scratch.dst_mapped_src.clear();
    scratch.dst_mapped_src.resize(dst_len, None);
    for entry in &mapper.simple_mappings {
        let a = usize::from(entry.bone_a);
        let b = usize::from(entry.bone_b);
        if a >= src_len || b >= dst_len {
            continue;
        }
        let src_rot = scratch.src_model_rots[a].unwrap_or(Quat::IDENTITY);
        scratch.dst_model_rots[b] = Some(normalize_quat(src_rot * entry.a_from_b_rot));
        scratch.dst_mapped_src[b] = Some(a);
    }

    let hara_ratio = compute_hara_height_ratio(dst_skel, src_skel);
    for b in 0..dst_len {
        let Some(a) = scratch.dst_mapped_src[b] else {
            continue;
        };
        let dst_rot_ms = scratch.dst_model_rots[b].unwrap_or(Quat::IDENTITY);
        let local_rot = if let Ok(p) = usize::try_from(dst_skel.bones[b].parent_index)
            && p < dst_len
            && p != b
        {
            let parent_rot_ms = scratch.dst_model_rots[p].unwrap_or(Quat::IDENTITY);
            normalize_quat(parent_rot_ms.conjugate() * dst_rot_ms)
        } else {
            dst_rot_ms
        };
        let delta_t =
            scratch.src_local_trs[a].translation - src_skel.bones[a].local_bind_trs.translation;
        let local_t = dst_skel.bones[b].local_bind_trs.translation + delta_t * hara_ratio;
        scratch.local_trs[b] = BoneTrs {
            translation: local_t,
            rotation: local_rot,
            scale: scratch.src_local_trs[a].scale,
        };
    }
}

fn compute_hara_height_ratio(dst_skel: &SkeletonAsset, src_skel: &SkeletonAsset) -> f32 {
    let Some(&dst_idx) = dst_skel.bone_name_to_index.get("n_hara") else {
        return 1.0;
    };
    let Some(&src_idx) = src_skel.bone_name_to_index.get("n_hara") else {
        return 1.0;
    };
    let dst_y = dst_skel.bones[dst_idx].local_bind_trs.translation.y;
    let src_y = src_skel.bones[src_idx].local_bind_trs.translation.y;
    if src_y.abs() > 1e-4 && dst_y.abs() > 1e-4 && src_y.is_finite() && dst_y.is_finite() {
        dst_y / src_y
    } else {
        1.0
    }
}

fn resolve_src_model_rot(
    idx: usize,
    skel: &SkeletonAsset,
    locals: &[BoneTrs],
    out: &mut [Option<Quat>],
    depth: usize,
) -> Quat {
    if let Some(q) = out[idx] {
        return q;
    }
    let local = locals[idx].rotation;
    let q = if depth < skel.bones.len()
        && let Ok(p) = usize::try_from(skel.bones[idx].parent_index)
        && p < skel.bones.len()
        && p != idx
    {
        normalize_quat(resolve_src_model_rot(p, skel, locals, out, depth + 1) * local)
    } else {
        normalize_quat(local)
    };
    out[idx] = Some(q);
    q
}

fn resolve_bind_model_rot(
    idx: usize,
    skel: &SkeletonAsset,
    out: &mut [Option<Quat>],
    depth: usize,
) -> Quat {
    if let Some(q) = out[idx] {
        return q;
    }
    let local = skel.bones[idx].local_bind_trs.rotation;
    let q = if depth < skel.bones.len()
        && let Ok(p) = usize::try_from(skel.bones[idx].parent_index)
        && p < skel.bones.len()
        && p != idx
    {
        normalize_quat(resolve_bind_model_rot(p, skel, out, depth + 1) * local)
    } else {
        normalize_quat(local)
    };
    out[idx] = Some(q);
    q
}

fn normalize_quat(raw: Quat) -> Quat {
    if raw.length_squared() > 1e-12 {
        raw.normalize()
    } else {
        Quat::IDENTITY
    }
}

fn compose_additive_trs(base: BoneTrs, delta: BoneTrs) -> BoneTrs {
    BoneTrs {
        translation: base.translation + delta.translation,
        rotation: normalize_quat(base.rotation * delta.rotation),
        scale: base.scale * delta.scale,
    }
}

fn appearance_pap_identity(appearance: &CharacterAppearanceSpec) -> (PapModelType, u16, u16) {
    match appearance {
        CharacterAppearanceSpec::Human(h) => {
            let race_code = if h.skeleton_id != 0 {
                h.skeleton_id
            } else {
                human_race_code(
                    h.customize[0],
                    h.customize[4],
                    h.customize[1],
                    h.customize[2],
                )
            };
            (PapModelType::Human, race_code, 1)
        }
        CharacterAppearanceSpec::Demihuman(d) => {
            (PapModelType::Demihuman, d.model_id, d.base_id.max(1))
        }
        CharacterAppearanceSpec::Monster(m) => {
            (PapModelType::Monster, m.model_id, m.base_id.max(1))
        }
    }
}

/// Encodes the expected `.sklb` `character_id` (`(model_type << 16) | model_id`) for `appearance`.
#[must_use]
pub fn appearance_base_char_id(appearance: &CharacterAppearanceSpec) -> u32 {
    let (model_type, model_id, _) = appearance_pap_identity(appearance);
    (u32::from(model_type.as_u16()) << 16) | u32::from(model_id)
}

/// Formats the base `.sklb` SqPack path for a packed `.pap`/`.sklb` `character_id`
/// (`(model_type << 16) | model_id`).
#[must_use]
pub fn base_sklb_path_for_char_id(char_id: u32) -> Option<String> {
    let model_type = PapModelType::from_u16((char_id >> 16) as u16).ok()?;
    let model_id = (char_id & 0xFFFF) as u16;
    if model_id == 0 {
        return None;
    }
    let (dir, prefix) = model_type.dir_and_prefix();
    Some(format!(
        "chara/{dir}/{prefix}{model_id:04}/skeleton/base/b0001/skl_{prefix}{model_id:04}b0001.sklb"
    ))
}

/// Bridges a generic `CharacterAppearanceSpec` to ordered `paploadtable.plt` idle `.pap` candidates.
#[must_use]
pub fn resolve_default_idle_candidates(
    appearance: &CharacterAppearanceSpec,
    plt: &PapLoadTable,
) -> Vec<String> {
    let (model_type, model_id, base_variant) = appearance_pap_identity(appearance);
    plt.resolve_idle_pap_paths(model_type, model_id, base_variant)
}

/// Resolves ordered, deduplicated `.pap` candidate paths for an optional `ActionTimeline.Key`
/// (`ENpcBase.col[0]`, e.g. `"event_base/event_base_waiter"`) via `paploadtable.plt` under
/// `"bt_common"`, appending canonical resident-idle candidates as graceful fallback.
#[must_use]
pub fn resolve_anim_candidates(
    appearance: &CharacterAppearanceSpec,
    timeline_key: Option<&str>,
    plt: &PapLoadTable,
) -> Vec<String> {
    let (model_type, model_id, base_variant) = appearance_pap_identity(appearance);
    let mut candidates = match timeline_key
        .map(str::trim)
        .filter(|k| !k.is_empty() && !k.eq_ignore_ascii_case("normal/idle"))
    {
        Some(key) => {
            plt.resolve_timeline_pap_paths(model_type, model_id, base_variant, "bt_common", key)
        }
        None => Vec::new(),
    };
    for fallback in plt.resolve_idle_pap_paths(model_type, model_id, base_variant) {
        if !candidates.iter().any(|existing| existing == &fallback) {
            candidates.push(fallback);
        }
    }
    candidates
}
