use crate::db::{FullEstateData, FurnitureRow, StoredHouseExterior, StoredHouseInterior};
use crate::editor::document::{
    AtmosphereSettings, EstateShellConfig, ExteriorSection, InteriorSection, PlacedObject,
    PresetDocument, PresetId, PresetMetadata, PresetSource, Transform3D, normalize_yaw,
    sanitize_finite,
};
use crate::housing_scene::ids::{
    ExteriorEntrance, ExteriorSurroundings, HouseSize, HousingDistrict, ObjectId, ZoneScope,
};
use crate::housing_scene::resolve_shell_territory;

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
    pub object_data: crate::db::FurnitureObjectData,
    pub hidden: bool,
    pub vfx_disabled: bool,
}

impl SceneInput {
    pub fn from_preset(doc: &PresetDocument) -> Self {
        Self::from_preset_with_furniture(doc, true)
    }

    pub fn from_preset_with_furniture(doc: &PresetDocument, include_furniture: bool) -> Self {
        let territory_id = resolve_shell_territory(
            doc.shell.territory_override,
            doc.shell.active_scope,
            doc.shell.size,
            doc.shell.district,
            doc.shell.renovation_row_id,
        );
        let furniture = if include_furniture {
            doc.scope_objects(doc.shell.active_scope)
        } else {
            &[]
        };
        let objects = furniture
            .iter()
            .map(|o| SceneInputObject {
                id: o.id,
                catalog_id: o.catalog_id,
                transform: o.transform,
                stain: o.stain,
                material_item_key: o.material_item_key,
                sgb_state: o.sgb_state,
                object_data: o.object_data.clone(),
                hidden: o.hidden,
                vfx_disabled: o.vfx_disabled,
            })
            .collect();
        let exterior = doc
            .exterior
            .as_ref()
            .map(|e| e.fixtures.clone())
            .unwrap_or_default();
        let exterior_entrance = doc
            .exterior
            .as_ref()
            .map_or(ExteriorEntrance::FrontCenter, |e| e.entrance)
            .clamp_for_size(doc.shell.size);
        let exterior_surroundings = doc
            .exterior
            .as_ref()
            .map_or(ExteriorSurroundings::MeadowStudio, |e| e.surroundings);
        Self {
            territory_id,
            scope: doc.shell.active_scope,
            size: doc.shell.size,
            is_single_room: doc.shell.size.is_single_room(),
            light_level: doc.atmosphere.light_level.min(5),
            enable_ssao: doc.atmosphere.enable_ssao,
            interior: doc.interior.fixtures.clone(),
            exterior,
            exterior_entrance,
            exterior_surroundings,
            objects,
        }
    }
}

pub fn preset_from_full_estate(
    data: &FullEstateData,
    id: PresetId,
    name_override: Option<String>,
    now_unix: u64,
) -> PresetDocument {
    let size = if data.estate.is_apartment {
        HouseSize::Apartment
    } else if data.is_fc_room {
        HouseSize::FcRoom
    } else {
        match data.estate.plot_size.clamp(0, 2) {
            0 => HouseSize::Small,
            1 => HouseSize::Medium,
            _ => HouseSize::Large,
        }
    };
    let district = HousingDistrict::from_ward_territory(data.estate.territory_type_id)
        .unwrap_or(HousingDistrict::LavenderBeds);
    let name = name_override
        .filter(|n| !n.trim().is_empty())
        .or_else(|| (!data.estate_name.trim().is_empty()).then(|| data.estate_name.clone()))
        .unwrap_or_else(|| format!("Estate {}", data.estate.land_ident));

    let mut next_id = 1u64;
    let convert = |rows: &[FurnitureRow], next: &mut u64| -> Vec<PlacedObject> {
        rows.iter()
            .map(|row| {
                let obj_id = ObjectId::new(*next).expect("next_id >= 1");
                *next = next.saturating_add(1);
                PlacedObject {
                    id: obj_id,
                    catalog_id: row.catalog_id,
                    item_id: row.item_id,
                    transform: Transform3D {
                        pos: [
                            sanitize_finite(row.pos[0], 0.0),
                            sanitize_finite(row.pos[1], 0.0),
                            sanitize_finite(row.pos[2], 0.0),
                        ],
                        rotation_rad: normalize_yaw(row.rotation),
                    },
                    stain: row.stain,
                    material_item_key: row.material_item_key,
                    sgb_state: 0,
                    object_data: row.object_data.clone(),
                    group_id: None,
                    locked: false,
                    hidden: false,
                    vfx_disabled: false,
                    label: String::new(),
                }
            })
            .collect()
    };

    let indoor_furniture = convert(&data.indoor_furniture, &mut next_id);
    let exterior = if data.exterior.is_some() || !data.outdoor_furniture.is_empty() {
        Some(ExteriorSection {
            fixtures: data.exterior.clone().unwrap_or_default(),
            entrance: ExteriorEntrance::FrontCenter,
            surroundings: ExteriorSurroundings::MeadowStudio,
            plot_index: None,
            furniture: convert(&data.outdoor_furniture, &mut next_id),
            groups: Vec::new(),
        })
    } else {
        None
    };

    let territory_override = if HousingDistrict::from_ward_territory(data.estate.territory_type_id)
        .is_none()
        && !size.is_single_room()
        && data.estate.interior.renovation_row_id == 0
    {
        Some(data.estate.territory_type_id)
    } else {
        None
    };

    PresetDocument {
        meta: PresetMetadata {
            id,
            name,
            description: String::new(),
            tags: vec!["world.db".to_owned()],
            created_at_unix: now_unix,
            updated_at_unix: now_unix,
            source: Some(PresetSource::WorldDb {
                land_ident: data.estate.land_ident,
                imported_at_unix: now_unix,
            }),
        },
        shell: EstateShellConfig {
            active_scope: ZoneScope::Interior,
            size,
            district,
            renovation_row_id: data.estate.interior.renovation_row_id,
            territory_override,
        },
        atmosphere: AtmosphereSettings {
            light_level: data.estate.light_level.min(5),
            enable_ssao: data.estate.enable_ssao,
            eorzea_hour: 12.0,
            weather_id: None,
        },
        interior: InteriorSection {
            fixtures: data.estate.interior.clone(),
            furniture: indoor_furniture,
            groups: Vec::new(),
        },
        exterior,
        cameras: Vec::new(),
        next_object_id: next_id.max(1),
        next_group_id: 1,
        ..PresetDocument::default()
    }
}
