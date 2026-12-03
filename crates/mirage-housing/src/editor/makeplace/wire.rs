use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::db::{FurnitureObjectData, StoredHouseExterior, StoredHouseInterior};
use crate::editor::document::{
    AtmosphereSettings, CameraBookmark, EstateShellConfig, ObjectGroup, PresetMetadata, Transform3D,
};
use crate::housing_scene::ids::{ExteriorEntrance, ExteriorSurroundings, GroupId};

pub(in crate::editor) const MIRAGE_PRISM_PROP_KEY: &str = "miragePrism";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MpTransform {
    pub location: [f32; 3],
    pub rotation: [f32; 4],
    pub scale: [f32; 3],
}

impl Default for MpTransform {
    fn default() -> Self {
        Self {
            location: [0.0, 0.0, 0.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [1.0, 1.0, 1.0],
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MpBasicItem {
    pub name: String,
    pub item_id: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MpFixture {
    #[serde(rename = "type")]
    pub kind: String,
    pub name: String,
    pub level: String,
    pub item_id: u32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub color: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MpFurniture {
    pub name: String,
    pub item_id: u32,
    pub transform: MpTransform,
    pub properties: Map<String, Value>,
    pub attachments: Vec<MpFurniture>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MpLayout {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub light_level: Option<f32>,
    pub player_transform: MpTransform,
    pub house_size: String,
    pub interior_scale: f32,
    pub interior_fixture: Vec<MpFixture>,
    pub interior_furniture: Vec<MpFurniture>,
    pub exterior_scale: f32,
    pub exterior_fixture: Vec<MpFixture>,
    pub exterior_furniture: Vec<MpFurniture>,
    pub properties: Map<String, Value>,
}

impl Default for MpLayout {
    fn default() -> Self {
        Self {
            light_level: None,
            player_transform: MpTransform::default(),
            house_size: "Large".to_owned(),
            interior_scale: 1.0,
            interior_fixture: Vec::new(),
            interior_furniture: Vec::new(),
            exterior_scale: 1.0,
            exterior_fixture: Vec::new(),
            exterior_furniture: Vec::new(),
            properties: Map::new(),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct MiragePrismExteriorExt {
    pub(super) fixtures: StoredHouseExterior,
    pub(super) entrance: ExteriorEntrance,
    pub(super) surroundings: ExteriorSurroundings,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) plot_index: Option<u8>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) groups: Vec<ObjectGroup>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(in crate::editor) struct MiragePrismLayoutExt {
    pub(super) schema_version: u32,
    pub(super) meta: PresetMetadata,
    pub(super) shell: EstateShellConfig,
    pub(super) atmosphere: AtmosphereSettings,
    pub(super) interior_fixtures: StoredHouseInterior,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) interior_groups: Vec<ObjectGroup>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) exterior: Option<MiragePrismExteriorExt>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) cameras: Vec<CameraBookmark>,
    pub(super) next_object_id: u64,
    pub(super) next_group_id: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(in crate::editor) struct MiragePrismFurnitureExt {
    pub(super) id: u64,
    pub(super) catalog_id: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) transform: Option<Transform3D>,
    pub(super) stain: u8,
    #[serde(default, skip_serializing_if = "is_zero_u16")]
    pub(super) material_item_key: u16,
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub(super) sgb_state: u8,
    #[serde(default, skip_serializing_if = "FurnitureObjectData::is_empty")]
    pub(super) object_data: FurnitureObjectData,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) group_id: Option<GroupId>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub(super) locked: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub(super) hidden: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub(super) vfx_disabled: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(super) label: String,
}

fn is_zero_u16(v: &u16) -> bool {
    *v == 0
}

fn is_zero_u8(v: &u8) -> bool {
    *v == 0
}

fn is_false(v: &bool) -> bool {
    !*v
}
