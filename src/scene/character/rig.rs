use std::collections::HashMap;

use glam::Mat4;

use crate::assets::anim::sklb::{SkeletonAsset, SklbVersion};
use crate::assets::skeleton::{JointMatrix3x4, MAX_SKIN_JOINTS};

/// An attached extra partial skeleton (`face`, `hair`, `met`, `top`, `tail`, `zear`)
/// with resolved `(extra_bone_index, base_bone_index)` model-space anchor pairs.
#[derive(Clone, Debug)]
pub struct AttachedPartialSkeleton {
    pub skeleton: SkeletonAsset,
    /// Anchor pairs `(extra_bone_idx, base_bone_idx)` whose model-space pose is replaced
    /// verbatim from `base_model_pose[base_bone_idx]` during FK evaluation.
    pub anchors: Vec<(usize, usize)>,
}

/// Multi-skeleton character rig combining an unbounded base `.sklb` (supports 264-bone `m0966`)
/// with zero or more attached extra partial skeletons using FFXIV's verified root-replacement rule.
#[derive(Clone, Debug)]
pub struct CharacterRig {
    pub base: SkeletonAsset,
    pub extras: Vec<AttachedPartialSkeleton>,
}

impl CharacterRig {
    #[must_use]
    pub fn new(base: SkeletonAsset) -> Self {
        Self {
            base,
            extras: Vec::new(),
        }
    }

    #[must_use]
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "Convenience constructor for M1 Wave 2B / M2 / M3")
    )]
    pub fn from_base_and_extras(base: SkeletonAsset, extras: Vec<SkeletonAsset>) -> Self {
        let mut rig = Self::new(base);
        for extra in extras {
            rig.attach_extra(extra);
        }
        rig
    }

    /// Attaches an extra partial skeleton (`face`, `hair`, `met`, `top`, etc.) onto `self.base`.
    pub fn attach_extra(&mut self, extra: SkeletonAsset) {
        let anchors = resolve_extra_anchors(&self.base, &extra);
        self.extras.push(AttachedPartialSkeleton {
            skeleton: extra,
            anchors,
        });
    }

    /// Evaluates the character's bind pose across `base` and all attached extra partial skeletons,
    /// writing unified `bone_name -> model_pose * inv_bind` skinning matrices into `out_skin`.
    /// Base skeleton entries take precedence over overlapping bone names (e.g. `j_kao`, `j_ago`).
    pub fn evaluate_bind_pose(&self, out_skin: &mut HashMap<String, Mat4>) {
        let base_locals: Vec<Mat4> = self.base.bones.iter().map(|b| b.local_bind).collect();
        self.evaluate_local_pose(&base_locals, out_skin);
    }

    /// Evaluates animated local bone transforms (`base_local_pose` indexed by `base.bones`)
    /// through `base` FK and extra partial-skeleton root-replacement FK into `out_skin`.
    pub fn evaluate_local_pose(
        &self,
        base_local_pose: &[Mat4],
        out_skin: &mut HashMap<String, Mat4>,
    ) {
        let base_count = self.base.bones.len();
        let mut base_model = vec![None; base_count];
        for i in 0..base_count {
            resolve_base_model(i, &self.base, base_local_pose, &mut base_model, 0);
        }
        let base_model_mats: Vec<Mat4> = base_model
            .into_iter()
            .enumerate()
            .map(|(i, m)| m.unwrap_or(self.base.bones[i].local_bind))
            .collect();

        let total_bones = base_count
            + self
                .extras
                .iter()
                .map(|e| e.skeleton.bones.len())
                .sum::<usize>();
        out_skin.clear();
        if out_skin.capacity() < total_bones {
            out_skin.reserve(total_bones - out_skin.capacity());
        }

        // Base skeleton bones take precedence for overlapping anchor names (`j_kao`, `j_ago`).
        for (i, bone) in self.base.bones.iter().enumerate() {
            out_skin.insert(bone.name.clone(), base_model_mats[i] * bone.inv_bind);
        }

        for extra in &self.extras {
            evaluate_partial_extra(extra, &base_model_mats, out_skin);
        }
    }

    /// Packs view-space `JointMatrix3x4` (`View * ModelWorld * SkinMatrix`) for one mesh's
    /// `bone_table`, padded with `JointMatrix3x4::from_mat4(view_world)` to `max(table.len(), 256)`.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "Non-deformed convenience wrapper verified by rig unit tests"
        )
    )]
    pub fn pack_view_space_joint_palette(
        &self,
        view_world: Mat4,
        bone_skin_map: &HashMap<String, Mat4>,
        mdl_bone_names: &[String],
        bone_table: &[u16],
        out: &mut Vec<JointMatrix3x4>,
    ) {
        self.pack_view_space_joint_palette_deformed(
            view_world,
            bone_skin_map,
            mdl_bone_names,
            bone_table,
            None,
            out,
        );
    }

    /// Packs view-space `JointMatrix3x4` (`View * ModelWorld * SkinMatrix * PbdDeformer`) for one
    /// mesh's `bone_table`, applying optional per-bone `.pbd` PreBoneDeformer matrices for racial
    /// gear fallback (`source_race != target_race`).
    pub fn pack_view_space_joint_palette_deformed(
        &self,
        view_world: Mat4,
        bone_skin_map: &HashMap<String, Mat4>,
        mdl_bone_names: &[String],
        bone_table: &[u16],
        pbd_deform: Option<&HashMap<String, Mat4>>,
        out: &mut Vec<JointMatrix3x4>,
    ) {
        let _ = &self.base;
        let target = bone_table.len().max(MAX_SKIN_JOINTS);
        let fallback_joint = JointMatrix3x4::from_mat4(view_world);
        out.clear();
        if out.capacity() < target {
            out.reserve(target - out.capacity());
        }
        for &mdl_bone_idx in bone_table {
            let bone_name = mdl_bone_names.get(usize::from(mdl_bone_idx));
            let skin_mat = bone_name
                .and_then(|name| bone_skin_map.get(name))
                .copied()
                .unwrap_or(Mat4::IDENTITY);
            let deform_mat = pbd_deform
                .and_then(|map| bone_name.and_then(|name| map.get(name)))
                .copied()
                .unwrap_or(Mat4::IDENTITY);
            out.push(JointMatrix3x4::from_mat4(
                view_world * skin_mat * deform_mat,
            ));
        }
        out.resize(target, fallback_joint);
    }
}

/// Resolves `(extra_bone_idx, base_bone_idx)` attachment anchors for V2.1 (`1031`), V2 (`0031`),
/// and V1 (`0021`) extra skeletons.
fn resolve_extra_anchors(base: &SkeletonAsset, extra: &SkeletonAsset) -> Vec<(usize, usize)> {
    let mut anchors = Vec::new();
    match extra.version {
        SklbVersion::V2_1031 => {
            for (k, &base_idx) in extra.connect_bone_ids.iter().enumerate() {
                if base_idx != u16::MAX
                    && k < extra.bones.len()
                    && usize::from(base_idx) < base.bones.len()
                {
                    anchors.push((k, usize::from(base_idx)));
                }
            }
        }
        SklbVersion::V2_0031 => {
            if let Some(base_idx) = extra.connect_bone_index
                && !extra.bones.is_empty()
                && usize::from(base_idx) < base.bones.len()
            {
                anchors.push((0, usize::from(base_idx)));
            }
        }
        SklbVersion::V1_0021 => {}
    }

    if anchors.is_empty() {
        for (k, bone) in extra.bones.iter().enumerate() {
            if bone.parent_index < 0
                && let Some(&base_idx) = base.bone_name_to_index.get(&bone.name)
            {
                anchors.push((k, base_idx));
            }
        }
    }
    anchors
}

fn resolve_base_model(
    idx: usize,
    base: &SkeletonAsset,
    locals: &[Mat4],
    out: &mut [Option<Mat4>],
    depth: usize,
) -> Mat4 {
    if let Some(m) = out[idx] {
        return m;
    }
    let local = locals
        .get(idx)
        .copied()
        .unwrap_or(base.bones[idx].local_bind);
    let m = if depth < base.bones.len()
        && let Ok(p) = usize::try_from(base.bones[idx].parent_index)
        && p < base.bones.len()
        && p != idx
    {
        resolve_base_model(p, base, locals, out, depth + 1) * local
    } else {
        local
    };
    out[idx] = Some(m);
    m
}

fn evaluate_partial_extra(
    extra: &AttachedPartialSkeleton,
    base_model_mats: &[Mat4],
    out_skin: &mut HashMap<String, Mat4>,
) {
    let n = extra.skeleton.bones.len();
    let mut model = vec![None; n];
    // Verified root-replacement rule: extra root/anchor bones store referencePose in character
    // model space (`== base.model_bind[connect_parent]`), so animated evaluation COPIES
    // `base_model_mats[base_idx]` verbatim instead of multiplying by `extra.local_bind[k]`.
    for &(extra_idx, base_idx) in &extra.anchors {
        if extra_idx < n && base_idx < base_model_mats.len() {
            model[extra_idx] = Some(base_model_mats[base_idx]);
        }
    }
    for i in 0..n {
        resolve_extra_model(i, &extra.skeleton, &mut model, 0);
    }
    for (i, bone) in extra.skeleton.bones.iter().enumerate() {
        let model_pose = model[i].unwrap_or(bone.local_bind);
        out_skin
            .entry(bone.name.clone())
            .or_insert(model_pose * bone.inv_bind);
    }
}

fn resolve_extra_model(
    idx: usize,
    extra: &SkeletonAsset,
    out: &mut [Option<Mat4>],
    depth: usize,
) -> Mat4 {
    if let Some(m) = out[idx] {
        return m;
    }
    let local = extra.bones[idx].local_bind;
    let m = if depth < extra.bones.len()
        && let Ok(p) = usize::try_from(extra.bones[idx].parent_index)
        && p < extra.bones.len()
        && p != idx
    {
        resolve_extra_model(p, extra, out, depth + 1) * local
    } else {
        local
    };
    out[idx] = Some(m);
    m
}

#[cfg(test)]
mod tests {
    use std::f32::consts::FRAC_PI_2;

    use glam::{Quat, Vec3};

    use super::*;
    use crate::assets::anim::sklb::{BoneTrs, SkeletonBone};

    fn make_bone(name: &str, parent: i16, t: Vec3, r: Quat, model_bind: Mat4) -> SkeletonBone {
        let trs = BoneTrs {
            translation: t,
            rotation: r,
            scale: Vec3::ONE,
        };
        SkeletonBone {
            name: name.to_owned(),
            parent_index: parent,
            local_bind_trs: trs,
            local_bind: trs.to_mat4(),
            model_bind,
            inv_bind: model_bind.inverse(),
        }
    }

    fn make_test_base() -> SkeletonAsset {
        // n_root(0) -> j_kubi(1) -> j_kao(2) -> j_ago(3)
        let m0 = Mat4::IDENTITY;
        let m1 = Mat4::from_translation(Vec3::new(0.0, 1.4, 0.0));
        let m2 = Mat4::from_translation(Vec3::new(0.0, 1.6, 0.04));
        let m3 = Mat4::from_translation(Vec3::new(0.0, 1.55, 0.05));
        let bones = vec![
            make_bone("n_root", -1, Vec3::ZERO, Quat::IDENTITY, m0),
            make_bone("j_kubi", 0, Vec3::new(0.0, 1.4, 0.0), Quat::IDENTITY, m1),
            make_bone("j_kao", 1, Vec3::new(0.0, 0.2, 0.04), Quat::IDENTITY, m2),
            make_bone("j_ago", 2, Vec3::new(0.0, -0.05, 0.01), Quat::IDENTITY, m3),
        ];
        let bone_name_to_index = bones
            .iter()
            .enumerate()
            .map(|(i, b)| (b.name.clone(), i))
            .collect();
        SkeletonAsset {
            version: SklbVersion::V2_0031,
            character_id: 101,
            connect_bone_index: None,
            connect_bone_ids: [u16::MAX; 4],
            skeleton_mapper_ids: [u32::MAX; 4],
            bones,
            bone_name_to_index,
            mappers: Vec::new(),
        }
    }

    #[test]
    fn quick_no_assets_havok_rig_root_replacement_merge_and_view_palette() {
        let base = make_test_base();
        let kao_bind = base.bones[2].model_bind;
        let ago_bind = base.bones[3].model_bind;

        // V2.1 (1031) face skeleton: root j_kao stored in model space, child j_ago, child j_f_lip.
        let lip_local = Vec3::new(0.0, -0.02, 0.06);
        let lip_model = kao_bind * Mat4::from_translation(lip_local);
        let face_bones = vec![
            make_bone(
                "j_kao",
                -1,
                kao_bind.w_axis.truncate(),
                Quat::IDENTITY,
                kao_bind,
            ),
            make_bone(
                "j_ago",
                0,
                Vec3::new(0.0, -0.05, 0.01),
                Quat::IDENTITY,
                ago_bind,
            ),
            make_bone("j_f_lip", 0, lip_local, Quat::IDENTITY, lip_model),
        ];
        let face = SkeletonAsset {
            version: SklbVersion::V2_1031,
            character_id: 101,
            connect_bone_index: None,
            connect_bone_ids: [2, 3, u16::MAX, u16::MAX],
            skeleton_mapper_ids: [u32::MAX; 4],
            bone_name_to_index: face_bones
                .iter()
                .enumerate()
                .map(|(i, b)| (b.name.clone(), i))
                .collect(),
            bones: face_bones,
            mappers: Vec::new(),
        };

        // V1 (0021) hair skeleton connecting via root name "j_kao" fallback.
        let bang_local = Vec3::new(0.0, 0.1, 0.08);
        let bang_model = kao_bind * Mat4::from_translation(bang_local);
        let hair_bones = vec![
            make_bone(
                "j_kao",
                -1,
                kao_bind.w_axis.truncate(),
                Quat::IDENTITY,
                kao_bind,
            ),
            make_bone("j_ex_h0002_ke_f", 0, bang_local, Quat::IDENTITY, bang_model),
        ];
        let hair = SkeletonAsset {
            version: SklbVersion::V1_0021,
            character_id: 101,
            connect_bone_index: None,
            connect_bone_ids: [u16::MAX; 4],
            skeleton_mapper_ids: [u32::MAX; 4],
            bone_name_to_index: hair_bones
                .iter()
                .enumerate()
                .map(|(i, b)| (b.name.clone(), i))
                .collect(),
            bones: hair_bones,
            mappers: Vec::new(),
        };

        let rig = CharacterRig::from_base_and_extras(base, vec![face, hair]);
        assert_eq!(rig.extras[0].anchors, vec![(0, 2), (1, 3)]);
        assert_eq!(rig.extras[1].anchors, vec![(0, 2)]);

        // 1. Bind pose MUST yield identity skin matrices for all base + extra bones (no double-translation!).
        let mut skin_bind = HashMap::new();
        rig.evaluate_bind_pose(&mut skin_bind);
        for name in [
            "n_root",
            "j_kubi",
            "j_kao",
            "j_ago",
            "j_f_lip",
            "j_ex_h0002_ke_f",
        ] {
            let m = skin_bind.get(name).expect("bone present in merged rig");
            let diff = (*m - Mat4::IDENTITY)
                .to_cols_array()
                .iter()
                .map(|v| v.abs())
                .fold(0.0f32, f32::max);
            assert!(diff < 1e-5, "bind skin matrix for {name} drifted by {diff}");
        }

        // 2. Animated head lift (+0.25m on j_kao) must carry j_f_lip and j_ex_h0002_ke_f by exactly +0.25m.
        let mut anim_locals: Vec<Mat4> = rig.base.bones.iter().map(|b| b.local_bind).collect();
        anim_locals[2] = Mat4::from_translation(Vec3::new(0.0, 0.45, 0.04)); // +0.25m in Y
        let mut skin_anim = HashMap::new();
        rig.evaluate_local_pose(&anim_locals, &mut skin_anim);
        for name in ["j_kao", "j_f_lip", "j_ex_h0002_ke_f"] {
            let pos_delta = skin_anim[name].transform_point3(Vec3::ZERO);
            assert!(
                (pos_delta - Vec3::new(0.0, 0.25, 0.0)).length() < 1e-5,
                "{name} moved by {pos_delta:?}"
            );
        }

        // 3. View-space JointMatrix3x4 palette packing (256-padded, matches View * ModelWorld * Skin).
        let view_world = Mat4::from_rotation_translation(
            Quat::from_rotation_y(FRAC_PI_2),
            Vec3::new(1.0, 2.0, -5.0),
        );
        let mdl_bones = vec![
            "j_kao".to_owned(),
            "j_f_lip".to_owned(),
            "j_ex_h0002_ke_f".to_owned(),
        ];
        let bone_table = [0u16, 1, 2];
        let mut palette = Vec::new();
        rig.pack_view_space_joint_palette(
            view_world,
            &skin_bind,
            &mdl_bones,
            &bone_table,
            &mut palette,
        );
        assert_eq!(palette.len(), MAX_SKIN_JOINTS);
        assert_eq!(palette[0], JointMatrix3x4::from_mat4(view_world));
        assert_eq!(palette[1], JointMatrix3x4::from_mat4(view_world));
        assert_eq!(palette[2], JointMatrix3x4::from_mat4(view_world));
        assert_eq!(palette[255], JointMatrix3x4::from_mat4(view_world));
    }
}
