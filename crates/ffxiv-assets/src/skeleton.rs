use bytemuck::{Pod, Zeroable};
use glam::Mat4;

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

/// Packs `count.max(MAX_SKIN_JOINTS)` identity `JointMatrix3x4` entries for `g_JointMatrixArray`.
pub fn pack_identity_joint_palette(count: usize) -> Vec<JointMatrix3x4> {
    let target = count.max(MAX_SKIN_JOINTS);
    vec![JointMatrix3x4::IDENTITY; target]
}
