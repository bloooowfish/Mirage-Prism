use serde::{Deserialize, Serialize};

use crate::housing_scene::ids::ExteriorFixtureKind;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StoredHouseInterior {
    pub renovation_row_id: u16,
    pub window_style: u16,
    pub window_stain: u8,
    pub door_style: u16,
    pub door_stain: u8,
    pub ground_walls: u32,
    pub ground_floor: u32,
    pub ground_chandelier: u32,
    pub top_walls: u32,
    pub top_floor: u32,
    pub top_chandelier: u32,
    pub cellar_walls: u32,
    pub cellar_floor: u32,
    pub cellar_chandelier: u32,
    pub grand_chandelier: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StoredHouseExterior {
    #[serde(alias = "roof")]
    pub roof_id: u32,
    #[serde(alias = "walls")]
    pub walls_id: u32,
    #[serde(alias = "windows")]
    pub windows_id: u32,
    #[serde(alias = "door")]
    pub door_id: u32,
    #[serde(alias = "roof_decor")]
    pub roof_fixture_id: u32,
    #[serde(alias = "wall_decor")]
    pub wall_fixture_id: u32,
    #[serde(alias = "signboard")]
    pub above_door_banner_id: u32,
    #[serde(alias = "fence")]
    pub fence_id: u32,
    pub roof_stain: u8,
    pub walls_stain: u8,
    pub windows_stain: u8,
    pub door_stain: u8,
    #[serde(alias = "roof_decor_stain")]
    pub roof_fixture_stain: u8,
    #[serde(alias = "wall_decor_stain")]
    pub wall_fixture_stain: u8,
    #[serde(alias = "signboard_stain")]
    pub above_door_banner_stain: u8,
    pub fence_stain: u8,
}

impl StoredHouseExterior {
    pub const fn part_id(&self, kind: ExteriorFixtureKind) -> u32 {
        match kind {
            ExteriorFixtureKind::Roof => self.roof_id,
            ExteriorFixtureKind::Wall => self.walls_id,
            ExteriorFixtureKind::Window => self.windows_id,
            ExteriorFixtureKind::Door => self.door_id,
            ExteriorFixtureKind::RoofDecor => self.roof_fixture_id,
            ExteriorFixtureKind::WallDecor => self.wall_fixture_id,
            ExteriorFixtureKind::Signboard => self.above_door_banner_id,
            ExteriorFixtureKind::Fence => self.fence_id,
        }
    }

    pub const fn part_stain(&self, kind: ExteriorFixtureKind) -> u8 {
        match kind {
            ExteriorFixtureKind::Roof => self.roof_stain,
            ExteriorFixtureKind::Wall => self.walls_stain,
            ExteriorFixtureKind::Window => self.windows_stain,
            ExteriorFixtureKind::Door => self.door_stain,
            ExteriorFixtureKind::RoofDecor => self.roof_fixture_stain,
            ExteriorFixtureKind::WallDecor => self.wall_fixture_stain,
            ExteriorFixtureKind::Signboard => self.above_door_banner_stain,
            ExteriorFixtureKind::Fence => self.fence_stain,
        }
    }

    pub fn set_part_id(&mut self, kind: ExteriorFixtureKind, id: u32) {
        match kind {
            ExteriorFixtureKind::Roof => self.roof_id = id,
            ExteriorFixtureKind::Wall => self.walls_id = id,
            ExteriorFixtureKind::Window => self.windows_id = id,
            ExteriorFixtureKind::Door => self.door_id = id,
            ExteriorFixtureKind::RoofDecor => self.roof_fixture_id = id,
            ExteriorFixtureKind::WallDecor => self.wall_fixture_id = id,
            ExteriorFixtureKind::Signboard => self.above_door_banner_id = id,
            ExteriorFixtureKind::Fence => self.fence_id = id,
        }
    }

    pub fn set_part_stain(&mut self, kind: ExteriorFixtureKind, stain: u8) {
        match kind {
            ExteriorFixtureKind::Roof => self.roof_stain = stain,
            ExteriorFixtureKind::Wall => self.walls_stain = stain,
            ExteriorFixtureKind::Window => self.windows_stain = stain,
            ExteriorFixtureKind::Door => self.door_stain = stain,
            ExteriorFixtureKind::RoofDecor => self.roof_fixture_stain = stain,
            ExteriorFixtureKind::WallDecor => self.wall_fixture_stain = stain,
            ExteriorFixtureKind::Signboard => self.above_door_banner_stain = stain,
            ExteriorFixtureKind::Fence => self.fence_stain = stain,
        }
    }

    pub fn apply_united_parts(&mut self, part_ids: [u32; 8]) {
        self.roof_id = part_ids[0];
        self.walls_id = part_ids[1];
        self.windows_id = part_ids[2];
        self.door_id = part_ids[3];
        self.roof_fixture_id = part_ids[4];
        self.wall_fixture_id = part_ids[5];
        self.above_door_banner_id = part_ids[6];
        self.fence_id = part_ids[7];
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AquariumObjectState {
    pub trim_item_id: u32,
    pub water_param: u16,
    pub fish_item_ids: [u32; 4],
    pub fish_params: [u16; 4],
}

fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

/// Persisted race/style & gender selection for an indoor housing employment NPC permit
/// (`UsageType == 3`, `HousingEmploymentNpcList`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct EmploymentNpcVariant {
    /// `HousingEmploymentNpcRace` row ID (`0..=15`).
    pub race_id: u8,
    /// `0` = Male / Unisex, `1` = Female.
    pub gender: u8,
    /// Optional explicit `ENpcBase` row ID pin (`0` omitted from JSON).
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub enpc_base_id: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FurnitureObjectData {
    pub aquarium: Option<AquariumObjectState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub npc_variant: Option<EmploymentNpcVariant>,
    pub values: Vec<u16>,
    pub param_a: Vec<u8>,
    pub param_b: Vec<u8>,
    pub param_c: Vec<u8>,
}

impl FurnitureObjectData {
    pub fn is_empty(&self) -> bool {
        self.aquarium.is_none()
            && self.npc_variant.is_none()
            && self.values.is_empty()
            && self.param_a.is_empty()
            && self.param_b.is_empty()
            && self.param_c.is_empty()
    }
}

#[derive(Clone, Debug)]
pub struct EstateRow {
    pub land_ident: i64,
    pub territory_type_id: u16,
    pub plot_size: i32,
    pub is_apartment: bool,
    pub light_level: u8,
    pub enable_ssao: bool,
    pub interior: StoredHouseInterior,
}

#[derive(Clone, Debug)]
pub struct FurnitureRow {
    pub slot: i32,
    pub item_id: u32,
    pub catalog_id: u16,
    pub material_item_key: u16,
    pub stain: u8,
    pub pos: [f32; 3],
    pub rotation: f32,
    pub object_data: FurnitureObjectData,
}

#[derive(Clone, Debug)]
pub struct EstateData {
    pub estate: EstateRow,
    pub furniture: Vec<FurnitureRow>,
}

#[cfg(test)]
#[derive(Clone, Debug)]
pub struct EstateSummaryRow {
    pub land_ident: i64,
    pub territory_type_id: u16,
    pub plot_size: i32,
    pub is_apartment: bool,
    pub is_fc_room: bool,
    pub renovation_row_id: u16,
    pub estate_name: String,
    pub owner_name: String,
    pub ward_index: Option<i32>,
    pub plot_index: Option<i32>,
    pub room_number: Option<i32>,
    pub indoor_count: usize,
    pub outdoor_count: usize,
}

#[derive(Clone, Debug)]
pub struct FullEstateData {
    pub estate: EstateRow,
    pub estate_name: String,
    pub is_fc_room: bool,
    pub exterior: Option<StoredHouseExterior>,
    pub indoor_furniture: Vec<FurnitureRow>,
    pub outdoor_furniture: Vec<FurnitureRow>,
}
