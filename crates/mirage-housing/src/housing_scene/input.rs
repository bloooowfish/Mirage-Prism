use std::f32::consts::{PI, TAU};

use glam::{Mat4, Vec3};
use serde::{Deserialize, Serialize};

use super::ids::{ExteriorEntrance, ExteriorSurroundings, HouseSize, ObjectId, ZoneScope};
use crate::model::{FurnitureObjectData, StoredHouseExterior, StoredHouseInterior};

/// Fallback horizontal collision radius when an item's local bounds are unavailable.
pub const DEFAULT_ITEM_COLLISION_RADIUS: f32 = 0.25;
const MIN_ITEM_COLLISION_RADIUS: f32 = 0.08;
const MAX_ITEM_COLLISION_RADIUS: f32 = 2.50;

/// Normalizes a Y-axis yaw angle (in radians) into `(-PI, PI]`. Non-finite inputs become `0.0`.
pub fn normalize_yaw(rad: f32) -> f32 {
    if !rad.is_finite() {
        return 0.0;
    }
    if rad > -PI && rad <= PI {
        return if rad == -0.0 { 0.0 } else { rad };
    }
    let mut wrapped = (rad + PI).rem_euclid(TAU) - PI;
    if wrapped <= -PI {
        wrapped += TAU;
    }
    if wrapped == -0.0 { 0.0 } else { wrapped }
}

pub fn sanitize_finite(v: f32, fallback: f32) -> f32 {
    if v.is_finite() { v } else { fallback }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Transform3D {
    pub pos: [f32; 3],
    pub rotation_rad: f32,
}

impl Transform3D {
    pub fn sanitized(self) -> Self {
        Self {
            pos: [
                sanitize_finite(self.pos[0], 0.0),
                sanitize_finite(self.pos[1], 0.0),
                sanitize_finite(self.pos[2], 0.0),
            ],
            rotation_rad: normalize_yaw(self.rotation_rad),
        }
    }

    pub fn to_mat4(self) -> Mat4 {
        Mat4::from_translation(Vec3::from_array(self.pos))
            * Mat4::from_rotation_y(self.rotation_rad)
    }
}

/// Retail `ffxiv_dx11.exe` `sub_14072F530` collision radius: `fminf(half_x, half_z)`.
pub fn compute_item_collision_radius(bounds_min: Vec3, bounds_max: Vec3) -> f32 {
    if !bounds_min.is_finite()
        || !bounds_max.is_finite()
        || bounds_max.x < bounds_min.x
        || bounds_max.z < bounds_min.z
    {
        return DEFAULT_ITEM_COLLISION_RADIUS;
    }
    let half_x = 0.5 * (bounds_max.x - bounds_min.x);
    let half_z = 0.5 * (bounds_max.z - bounds_min.z);
    if half_x <= 1e-4 && half_z <= 1e-4 {
        return DEFAULT_ITEM_COLLISION_RADIUS;
    }
    half_x
        .min(half_z)
        .clamp(MIN_ITEM_COLLISION_RADIUS, MAX_ITEM_COLLISION_RADIUS)
}

/// Full build specification for a single placed item spliced in or out of `SceneGpuData`.
#[derive(Clone, Debug, PartialEq)]
pub struct ObjectBuildSpec {
    pub id: ObjectId,
    pub scope: ZoneScope,
    pub catalog_id: u16,
    pub world: Mat4,
    pub stain: u8,
    pub material_item_key: u16,
    pub object_data: FurnitureObjectData,
    pub sgb_state: u8,
    pub hidden: bool,
    pub vfx_disabled: bool,
}

/// Unified scene build input bridged from either a `PresetDocument` or legacy `EstateData`.
#[derive(Clone, Debug, PartialEq)]
pub struct SceneInput {
    pub territory_id: u16,
    pub scope: ZoneScope,
    pub size: HouseSize,
    pub is_single_room: bool,
    pub light_level: u8,
    pub enable_ssao: bool,
    pub interior: StoredHouseInterior,
    pub exterior: StoredHouseExterior,
    pub exterior_entrance: ExteriorEntrance,
    pub exterior_surroundings: ExteriorSurroundings,
    pub objects: Vec<SceneInputObject>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SceneInputObject {
    pub id: ObjectId,
    pub catalog_id: u16,
    pub transform: Transform3D,
    pub stain: u8,
    pub material_item_key: u16,
    pub sgb_state: u8,
    pub object_data: FurnitureObjectData,
    pub hidden: bool,
    pub vfx_disabled: bool,
}
