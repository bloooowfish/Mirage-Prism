use std::collections::HashMap;

use anyhow::{Result, anyhow};
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Quat, Vec3};
use physis::pap::Pap;
use physis::skeleton::Skeleton;
use physis::{Platform, ReadableFile};

pub const MAX_SKIN_JOINTS: usize = 256;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct JointMatrix3x4 {
    /// Column-major 3x4 affine matrix (`col0.xyz`, `col1.xyz`, `col2.xyz`, `col3.xyz`, 48 bytes).
    /// Matches `StructuredBuffer<float3x4>` (`stride=48`) in `bgskin.shpk` / `character*.shpk`.
    pub data: [f32; 12],
}

impl JointMatrix3x4 {
    pub const IDENTITY: Self = Self {
        data: [
            1.0, 0.0, 0.0, // col 0
            0.0, 1.0, 0.0, // col 1
            0.0, 0.0, 1.0, // col 2
            0.0, 0.0, 0.0, // col 3
        ],
    };

    pub fn from_mat4(m: Mat4) -> Self {
        Self {
            data: [
                m.x_axis.x, m.x_axis.y, m.x_axis.z, m.y_axis.x, m.y_axis.y, m.y_axis.z, m.z_axis.x,
                m.z_axis.y, m.z_axis.z, m.w_axis.x, m.w_axis.y, m.w_axis.z,
            ],
        }
    }
}

#[derive(Clone, Debug)]
#[expect(
    dead_code,
    reason = "Preserve the bone hierarchy and bind-pose metadata for parsed rigs."
)]
pub struct RigBone {
    pub name: String,
    pub parent_index: i32,
    pub local_bind: Mat4,
    pub model_bind: Mat4,
    pub inv_bind: Mat4,
}

#[derive(Clone, Debug)]
pub struct SkeletonRig {
    pub bones: Vec<RigBone>,
    pub bone_name_to_index: HashMap<String, usize>,
}

#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "Asset parity tests load rigs while normal housing draws use the identity palette."
    )
)]
impl SkeletonRig {
    pub fn parse_sklb(data: &[u8]) -> Result<Self> {
        let skel = Skeleton::from_existing(Platform::Win32, data)
            .map_err(|e| anyhow!("Failed to parse SKLB skeleton: {e:?}"))?;

        let n = skel.bones.len();
        let mut local_binds = Vec::with_capacity(n);
        let mut parents = Vec::with_capacity(n);
        let mut names = Vec::with_capacity(n);
        let mut bone_name_to_index = HashMap::with_capacity(n);

        for (idx, b) in skel.bones.iter().enumerate() {
            let rot = Quat::from_xyzw(b.rotation[0], b.rotation[1], b.rotation[2], b.rotation[3]);
            let rot = if rot.length_squared() > 1e-6 {
                rot.normalize()
            } else {
                Quat::IDENTITY
            };
            let local = Mat4::from_scale_rotation_translation(
                Vec3::from(b.scale),
                rot,
                Vec3::from(b.position),
            );
            bone_name_to_index.insert(b.name.clone(), idx);
            local_binds.push(local);
            parents.push(b.parent_index);
            names.push(b.name.clone());
        }

        let mut model_binds = vec![None; n];
        for i in 0..n {
            compute_model_bind(i, &parents, &local_binds, &mut model_binds, 0);
        }

        let bones = (0..n)
            .map(|i| {
                let model_bind = model_binds[i].unwrap_or(local_binds[i]);
                RigBone {
                    name: names[i].clone(),
                    parent_index: parents[i],
                    local_bind: local_binds[i],
                    model_bind,
                    inv_bind: model_bind.inverse(),
                }
            })
            .collect();

        Ok(Self {
            bones,
            bone_name_to_index,
        })
    }

    pub fn bind_pose_skin_matrices(
        &self,
        mdl_bone_names: &[String],
        bone_table: &[u16],
    ) -> Vec<Mat4> {
        bone_table
            .iter()
            .map(|&mdl_bone_idx| {
                if let Some(name) = mdl_bone_names.get(mdl_bone_idx as usize)
                    && let Some(&rig_idx) = self.bone_name_to_index.get(name)
                {
                    self.bones[rig_idx].model_bind * self.bones[rig_idx].inv_bind
                } else {
                    Mat4::IDENTITY
                }
            })
            .collect()
    }
}

fn compute_model_bind(
    idx: usize,
    parents: &[i32],
    locals: &[Mat4],
    out: &mut [Option<Mat4>],
    depth: usize,
) -> Mat4 {
    if let Some(m) = out[idx] {
        return m;
    }
    let m = if depth < locals.len()
        && let Ok(p) = usize::try_from(parents[idx])
        && p < locals.len()
        && p != idx
    {
        compute_model_bind(p, parents, locals, out, depth + 1) * locals[idx]
    } else {
        locals[idx]
    };
    out[idx] = Some(m);
    m
}

#[derive(Clone, Debug)]
#[expect(
    dead_code,
    reason = "Keep animation clip names from parsed PAP records."
)]
pub struct PapClipEntry {
    pub name: String,
}

#[derive(Clone, Debug)]
#[expect(
    dead_code,
    reason = "Keep the model type and clip metadata of a parsed PAP."
)]
pub struct PapClipInfo {
    pub model_type: String,
    pub clips: Vec<PapClipEntry>,
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "The asset parity tests inspect PAP metadata.")
)]
impl PapClipInfo {
    pub fn parse_pap(data: &[u8]) -> Result<Self> {
        let pap = Pap::from_existing(Platform::Win32, data)
            .map_err(|e| anyhow!("Failed to parse PAP animation: {e:?}"))?;
        let model_type = format!("{:?}", pap.model_type);
        let clips = pap
            .animations
            .into_iter()
            .map(|a| PapClipEntry { name: a.name })
            .collect();
        Ok(Self { model_type, clips })
    }
}

/// Packs `count.max(MAX_SKIN_JOINTS)` identity `JointMatrix3x4` entries for `g_JointMatrixArray`.
pub fn pack_identity_joint_palette(count: usize) -> Vec<JointMatrix3x4> {
    let target = count.max(MAX_SKIN_JOINTS);
    vec![JointMatrix3x4::IDENTITY; target]
}

/// Packs bone skinning matrices into `JointMatrix3x4` (`48` bytes each), padded with identity matrices to `count.max(MAX_SKIN_JOINTS)`.
#[expect(
    dead_code,
    reason = "Retain palette packing for animated skinning matrices."
)]
pub fn pack_pose_palette(matrices: &[Mat4], count: usize) -> Vec<JointMatrix3x4> {
    let target = count.max(MAX_SKIN_JOINTS);
    let mut out = Vec::with_capacity(target);
    for m in matrices.iter().take(target) {
        out.push(JointMatrix3x4::from_mat4(*m));
    }
    while out.len() < target {
        out.push(JointMatrix3x4::IDENTITY);
    }
    out
}
