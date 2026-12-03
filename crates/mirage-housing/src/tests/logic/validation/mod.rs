mod bounds_and_pcb;
mod caps_and_pile;
mod retail_and_catalog;

use glam::Vec3;

use crate::assets::pcb::{
    PCB_MAT_FLOOR, PCB_MAT_OBSTACLE, PCB_MAT_TABLETOP, PCB_MAT_WALL, PcbTriangle,
};
use crate::catalog::types::{FurnitureEntry, PlacementCategory, SpecialBehavior};
use crate::editor::document::{PlacedObject, Transform3D};
use crate::housing_scene::ids::ObjectId;
use crate::scene::collision::ShellCollisionData;

pub(super) fn make_entry(
    catalog_id: u16,
    category: PlacementCategory,
    special: SpecialBehavior,
    pile_limit_id: u8,
) -> FurnitureEntry {
    FurnitureEntry {
        domain: category.scope(),
        catalog_id,
        item_id: 20_000 + u32::from(catalog_id),
        model_key: catalog_id,
        category,
        sub_tags: 0,
        role_mask: 0,
        has_sgb_light: false,
        has_lightshaft: false,
        has_vfx: false,
        sgb_switch: Default::default(),
        special,
        pile_limit_id,
        dye_count: 1,
        destroy_on_removal: false,
        allow_storeroom: true,
        icon_id: 0,
        sort_key: catalog_id,
        name: format!("Item {catalog_id}"),
        description: String::new(),
        alias_name: String::new(),
        name_folded: format!("item {catalog_id}"),
        alias_folded: String::new(),
        chosung: String::new(),
    }
}

pub(super) fn make_placed(id: u64, catalog_id: u16, pos: [f32; 3], yaw: f32) -> PlacedObject {
    PlacedObject {
        id: ObjectId::new(id).expect("non-zero test ObjectId"),
        catalog_id,
        item_id: 20_000 + u32::from(catalog_id),
        transform: Transform3D {
            pos,
            rotation_rad: yaw,
        },
        ..PlacedObject::default()
    }
}

pub(super) fn make_room_shell() -> ShellCollisionData {
    let tris = vec![
        // Floor at y = 0 covering [-5, 5] x [-5, 5]
        PcbTriangle {
            v0: Vec3::new(-5.0, 0.0, -5.0),
            v1: Vec3::new(5.0, 0.0, -5.0),
            v2: Vec3::new(5.0, 0.0, 5.0),
            normal: Vec3::Y,
            material: PCB_MAT_FLOOR,
        },
        PcbTriangle {
            v0: Vec3::new(-5.0, 0.0, -5.0),
            v1: Vec3::new(5.0, 0.0, 5.0),
            v2: Vec3::new(-5.0, 0.0, 5.0),
            normal: Vec3::Y,
            material: PCB_MAT_FLOOR,
        },
        // North wall at z = -5, y in [0, 4]
        PcbTriangle {
            v0: Vec3::new(-5.0, 0.0, -5.0),
            v1: Vec3::new(5.0, 0.0, -5.0),
            v2: Vec3::new(5.0, 4.0, -5.0),
            normal: Vec3::Z,
            material: PCB_MAT_WALL | PCB_MAT_OBSTACLE,
        },
        PcbTriangle {
            v0: Vec3::new(-5.0, 0.0, -5.0),
            v1: Vec3::new(5.0, 4.0, -5.0),
            v2: Vec3::new(-5.0, 4.0, -5.0),
            normal: Vec3::Z,
            material: PCB_MAT_WALL | PCB_MAT_OBSTACLE,
        },
        // Built-in shelf tabletop at y = 1.0 covering [1, 3] x [-1, 1]
        PcbTriangle {
            v0: Vec3::new(1.0, 1.0, -1.0),
            v1: Vec3::new(3.0, 1.0, -1.0),
            v2: Vec3::new(3.0, 1.0, 1.0),
            normal: Vec3::Y,
            material: PCB_MAT_TABLETOP,
        },
        PcbTriangle {
            v0: Vec3::new(1.0, 1.0, -1.0),
            v1: Vec3::new(3.0, 1.0, 1.0),
            v2: Vec3::new(1.0, 1.0, 1.0),
            normal: Vec3::Y,
            material: PCB_MAT_TABLETOP,
        },
    ];

    ShellCollisionData::from_world_triangles(
        tris,
        Vec3::new(-5.0, 0.0, -5.0),
        Vec3::new(5.0, 4.0, 5.0),
    )
}
