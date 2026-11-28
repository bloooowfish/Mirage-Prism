use std::collections::HashMap;

use glam::{Mat4, Quat};

use crate::assets::anim::pap::{BoundPapClip, PapModelType};
use crate::assets::anim::plt::PapLoadTable;
use crate::assets::anim::sklb::BoneTrs;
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

/// Evaluates `clip` at `time_sec` on `rig`, applying `hkaSkeletonMapper` retargeting whenever
/// `pap_char_id != rig.base.character_id`, preserving `n_hara` translation, supporting `Normal`
/// and `Additive` blend hints, and propagating extra `.sklb` root-replacement FK into
/// `scratch.skin_map`.
pub fn evaluate_clip_pose(
    rig: &CharacterRig,
    pap_char_id: u32,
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

    if let Some(m) = mapper {
        let max_src = m
            .simple_mappings
            .iter()
            .map(|&(a, _)| usize::from(a))
            .max()
            .map_or(0, |v| v + 1);
        scratch.mapper_lut.clear();
        scratch.mapper_lut.resize(max_src, None);
        for &(src, dst) in &m.simple_mappings {
            scratch.mapper_lut[usize::from(src)] = Some(usize::from(dst));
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

fn compose_additive_trs(base: BoneTrs, delta: BoneTrs) -> BoneTrs {
    let raw_rot = base.rotation * delta.rotation;
    let rotation = if raw_rot.length_squared() > 1e-12 {
        raw_rot.normalize()
    } else {
        Quat::IDENTITY
    };
    BoneTrs {
        translation: base.translation + delta.translation,
        rotation,
        scale: base.scale * delta.scale,
    }
}

/// Bridges a generic `CharacterAppearanceSpec` to ordered `paploadtable.plt` idle `.pap` candidates.
#[must_use]
pub fn resolve_default_idle_candidates(
    appearance: &CharacterAppearanceSpec,
    plt: &PapLoadTable,
) -> Vec<String> {
    match appearance {
        CharacterAppearanceSpec::Human(h) => {
            let race_code = if h.skeleton_id != 0 {
                h.skeleton_id
            } else {
                human_race_code(
                    h.customize[0],
                    h.customize[4],
                    h.customize[1],
                    h.customize[3],
                )
            };
            plt.resolve_idle_pap_paths(PapModelType::Human, race_code, 1)
        }
        CharacterAppearanceSpec::Demihuman(d) => {
            plt.resolve_idle_pap_paths(PapModelType::Demihuman, d.model_id, d.base_id.max(1))
        }
        CharacterAppearanceSpec::Monster(m) => {
            plt.resolve_idle_pap_paths(PapModelType::Monster, m.model_id, m.base_id.max(1))
        }
    }
}
