use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::catalog::HousingCatalog;
use crate::catalog::types::{FixtureEntry, FixtureSlotKind, SwitchPolarity};
use crate::db::{FurnitureObjectData, StoredHouseExterior, StoredHouseInterior};
use crate::editor::document::{
    AtmosphereSettings, CameraBookmark, EstateShellConfig, ExteriorSection, InteriorSection,
    ObjectGroup, PRESET_FORMAT_TAG, PRESET_SCHEMA_VERSION, PlacedObject, PresetDocument, PresetId,
    PresetMetadata, PresetSource, Transform3D, normalize_yaw, sanitize_finite,
};
use crate::housing_scene::ids::{
    ExteriorEntrance, ExteriorFixtureKind, ExteriorSurroundings, GroupId, HouseSize,
    HousingDistrict, ObjectId, ZoneScope,
};

mod input;
pub use input::PresetInput;

const MIRAGE_PRISM_PROP_KEY: &str = "miragePrism";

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
struct MiragePrismExteriorExt {
    fixtures: StoredHouseExterior,
    entrance: ExteriorEntrance,
    surroundings: ExteriorSurroundings,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    plot_index: Option<u8>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    groups: Vec<ObjectGroup>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct MiragePrismLayoutExt {
    schema_version: u32,
    meta: PresetMetadata,
    shell: EstateShellConfig,
    atmosphere: AtmosphereSettings,
    interior_fixtures: StoredHouseInterior,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    interior_groups: Vec<ObjectGroup>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    exterior: Option<MiragePrismExteriorExt>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    cameras: Vec<CameraBookmark>,
    next_object_id: u64,
    next_group_id: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct MiragePrismFurnitureExt {
    id: u64,
    catalog_id: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    transform: Option<Transform3D>,
    stain: u8,
    #[serde(default, skip_serializing_if = "is_zero_u16")]
    material_item_key: u16,
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    sgb_state: u8,
    #[serde(default, skip_serializing_if = "FurnitureObjectData::is_empty")]
    object_data: FurnitureObjectData,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    group_id: Option<GroupId>,
    #[serde(default, skip_serializing_if = "is_false")]
    locked: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    hidden: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    vfx_disabled: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    label: String,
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

/// Converts yaw around FFXIV +Y into the MakePlace / ReMakePlace Z-up quaternion (`rotation = [0, 0, sin(-yaw/2), cos(-yaw/2)]`).
pub(crate) fn yaw_to_makeplace_quat(rotation_rad: f32) -> [f32; 4] {
    let half = -normalize_yaw(rotation_rad) * 0.5;
    [0.0, 0.0, clean_zero(half.sin()), clean_zero(half.cos())]
}

/// Decodes a MakePlace / ReMakePlace quaternion (`-ComputeZAngle(q)`) back into Mirage Prism Y-yaw radians.
pub(crate) fn makeplace_quat_to_yaw(q: [f32; 4]) -> f32 {
    let [x, y, z, w] = q;
    if !x.is_finite() || !y.is_finite() || !z.is_finite() || !w.is_finite() {
        return 0.0;
    }
    let siny_cosp = 2.0 * (w * z + x * y);
    let cosy_cosp = 1.0 - 2.0 * (y * y + z * z);
    normalize_yaw(-siny_cosp.atan2(cosy_cosp))
}

fn clean_zero(v: f32) -> f32 {
    let f = sanitize_finite(v, 0.0);
    if f.abs() < 1e-6 { 0.0 } else { f }
}

fn mp_house_size_label(size: HouseSize) -> &'static str {
    match size {
        HouseSize::Small => "Small",
        HouseSize::Medium => "Medium",
        HouseSize::Large => "Large",
        HouseSize::Apartment | HouseSize::FcRoom => "Apartment",
    }
}

fn parse_mp_house_size(raw: &str) -> HouseSize {
    match raw.trim().to_ascii_lowercase().as_str() {
        "small" | "cottage" | "s" => HouseSize::Small,
        "medium" | "house" | "m" => HouseSize::Medium,
        "large" | "mansion" | "l" => HouseSize::Large,
        "apartment" => HouseSize::Apartment,
        "fcroom" | "fc_room" | "fc room" | "private chambers" => HouseSize::FcRoom,
        _ => HouseSize::Large,
    }
}

fn mp_district_label(district: HousingDistrict) -> &'static str {
    match district {
        HousingDistrict::Mist => "Mist",
        HousingDistrict::LavenderBeds => "Lavender Beds",
        HousingDistrict::Goblet => "Goblet",
        HousingDistrict::Shirogane => "Shirogane",
        HousingDistrict::Empyreum => "Empyreum",
    }
}

fn mp_interior_district_label(district: HousingDistrict, renovation_row_id: u16) -> &'static str {
    match renovation_row_id {
        16..=18 => "Minimalist",
        19..=21 => "Dark Minimalist",
        _ => mp_district_label(district),
    }
}

fn mp_entrance_layout_label(entrance: ExteriorEntrance) -> &'static str {
    match entrance {
        ExteriorEntrance::FrontCenter => "Center",
        ExteriorEntrance::FrontLeft => "Left",
        ExteriorEntrance::FrontRight => "Right",
        ExteriorEntrance::FrontFarRight => "Far Right",
        ExteriorEntrance::RightSideFront => "Right Side Front",
        ExteriorEntrance::RightSideCenter => "Right Side Center",
        ExteriorEntrance::LeftSideCenter => "Left Side Center",
        ExteriorEntrance::LeftSideFront => "Left Side Front",
    }
}

fn ffxiv_light_level_to_mp(level: u8) -> f32 {
    let clamped = f32::from(level.min(5));
    ((1.0 - clamped / 5.0) * 1000.0).round() / 1000.0
}

fn parse_mp_light_level(raw: Option<f32>) -> u8 {
    let Some(v) = raw.filter(|v| v.is_finite()) else {
        return 0;
    };
    if v <= 1.0 {
        ((1.0 - v.clamp(0.0, 1.0)) * 5.0).round() as u8
    } else {
        (v.round() as u8).min(5)
    }
}

fn parse_mp_district(raw: &str) -> Option<HousingDistrict> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "mist" => Some(HousingDistrict::Mist),
        "lavender beds" | "lavender_beds" => Some(HousingDistrict::LavenderBeds),
        "goblet" | "the goblet" => Some(HousingDistrict::Goblet),
        "shirogane" => Some(HousingDistrict::Shirogane),
        "empyreum" => Some(HousingDistrict::Empyreum),
        _ => None,
    }
}

pub fn encode_makeplace_json(
    doc: &PresetDocument,
    catalog: Option<&HousingCatalog>,
) -> Result<String> {
    let mut clean = doc.clone();
    clean.validate_and_sanitize()?;
    let layout = document_to_makeplace(&clean, catalog)?;
    Ok(serde_json::to_string_pretty(&layout)?)
}

pub fn decode_preset_json(
    raw: &str,
    fallback_name: Option<&str>,
    catalog: Option<&HousingCatalog>,
) -> Result<PresetDocument> {
    PresetInput::parse(raw, fallback_name)?.resolve(catalog)
}

fn document_to_makeplace(
    doc: &PresetDocument,
    catalog: Option<&HousingCatalog>,
) -> Result<MpLayout> {
    let ext_meta = doc.exterior.as_ref().map(|e| MiragePrismExteriorExt {
        fixtures: e.fixtures.clone(),
        entrance: e.entrance,
        surroundings: e.surroundings,
        plot_index: e.plot_index,
        groups: e.groups.clone(),
    });
    let layout_ext = MiragePrismLayoutExt {
        schema_version: PRESET_SCHEMA_VERSION,
        meta: doc.meta.clone(),
        shell: doc.shell.clone(),
        atmosphere: doc.atmosphere,
        interior_fixtures: doc.interior.fixtures.clone(),
        interior_groups: doc.interior.groups.clone(),
        exterior: ext_meta,
        cameras: doc.cameras.clone(),
        next_object_id: doc.next_object_id,
        next_group_id: doc.next_group_id,
    };

    let mut properties = Map::new();
    if !doc.shell.size.is_single_room()
        && let Some(ext) = &doc.exterior
    {
        properties.insert(
            "entranceLayout".to_owned(),
            Value::String(
                mp_entrance_layout_label(ext.entrance.clamp_for_size(doc.shell.size)).to_owned(),
            ),
        );
    }
    properties.insert(
        MIRAGE_PRISM_PROP_KEY.to_owned(),
        serde_json::to_value(layout_ext)?,
    );

    let interior_fixture = export_interior_fixtures(doc, catalog);
    let interior_furniture = doc
        .interior
        .furniture
        .iter()
        .map(|obj| export_furniture_item(obj, ZoneScope::Interior, catalog))
        .collect::<Result<Vec<_>>>()?;

    let (exterior_fixture, exterior_furniture) = match &doc.exterior {
        Some(ext) => {
            let fixtures = export_exterior_fixtures(ext, doc.shell.size, catalog);
            let furniture = ext
                .furniture
                .iter()
                .map(|obj| export_furniture_item(obj, ZoneScope::Exterior, catalog))
                .collect::<Result<Vec<_>>>()?;
            (fixtures, furniture)
        }
        None => (Vec::new(), Vec::new()),
    };

    Ok(MpLayout {
        light_level: Some(ffxiv_light_level_to_mp(doc.atmosphere.light_level)),
        player_transform: MpTransform::default(),
        house_size: mp_house_size_label(doc.shell.size).to_owned(),
        interior_scale: 1.0,
        interior_fixture,
        interior_furniture,
        exterior_scale: 1.0,
        exterior_fixture,
        exterior_furniture,
        properties,
    })
}

fn export_furniture_item(
    obj: &PlacedObject,
    scope: ZoneScope,
    catalog: Option<&HousingCatalog>,
) -> Result<MpFurniture> {
    let entry = catalog.and_then(|cat| cat.furniture_by_catalog(scope, obj.catalog_id));
    let item_id = if obj.item_id != 0 {
        obj.item_id
    } else {
        entry.map_or(0, |e| e.item_id)
    };
    let name = match (catalog, entry) {
        (Some(cat), Some(e)) => cat
            .preferred_english_name(&e.name, &e.alias_name)
            .to_owned(),
        _ if !obj.label.trim().is_empty() => obj.label.clone(),
        _ => String::new(),
    };

    let mut properties = Map::new();
    if obj.stain != 0
        && let Some(stain) = catalog.and_then(|cat| cat.stain_by_id(obj.stain))
    {
        let [r, g, b] = stain.srgb;
        properties.insert(
            "color".to_owned(),
            Value::String(format!("{r:02X}{g:02X}{b:02X}FF")),
        );
    }
    if obj.material_item_key != 0
        && let Some(cat) = catalog
        && let Some(mat) = cat.material_by_key(obj.material_item_key)
    {
        let mat_item = MpBasicItem {
            name: cat
                .preferred_english_name(&mat.name, &mat.alias_name)
                .to_owned(),
            item_id: mat.item_id,
        };
        properties.insert("material".to_owned(), serde_json::to_value(mat_item)?);
    }
    if let Some(e) = entry
        && e.sgb_switch.polarity == SwitchPolarity::ClosedToOpen
        && obj.sgb_state == e.sgb_switch.primary_alt_state()
        && obj.sgb_state != 0
    {
        properties.insert("isOpen".to_owned(), Value::Bool(true));
    }

    let mp_ext = MiragePrismFurnitureExt {
        id: obj.id.0.get(),
        catalog_id: obj.catalog_id,
        transform: Some(obj.transform),
        stain: obj.stain,
        material_item_key: obj.material_item_key,
        sgb_state: obj.sgb_state,
        object_data: obj.object_data.clone(),
        group_id: obj.group_id,
        locked: obj.locked,
        hidden: obj.hidden,
        vfx_disabled: obj.vfx_disabled,
        label: obj.label.clone(),
    };
    properties.insert(
        MIRAGE_PRISM_PROP_KEY.to_owned(),
        serde_json::to_value(mp_ext)?,
    );

    Ok(MpFurniture {
        name,
        item_id,
        transform: MpTransform {
            location: [
                clean_zero(obj.transform.pos[0]),
                clean_zero(obj.transform.pos[2]),
                clean_zero(obj.transform.pos[1]),
            ],
            rotation: yaw_to_makeplace_quat(obj.transform.rotation_rad),
            scale: [1.0, 1.0, 1.0],
        },
        properties,
        attachments: Vec::new(),
    })
}

fn resolve_mp_interior_fixture(
    catalog: Option<&HousingCatalog>,
    slot_kind: FixtureSlotKind,
    plot_size: Option<u8>,
    fixture_id: u32,
) -> Option<(String, u32)> {
    let cat = catalog?;
    if let Some(f) = cat.fixture_by_id(slot_kind, fixture_id) {
        return Some((
            cat.preferred_english_name(&f.name, &f.alias_name)
                .to_owned(),
            f.item_id,
        ));
    }
    let idx = match slot_kind {
        FixtureSlotKind::InteriorWindow => 2,
        FixtureSlotKind::InteriorDoor => 3,
        _ => return None,
    };
    cat.fixtures_by_kind(FixtureSlotKind::UnitedExterior)
        .find(|u| {
            u.plot_size.is_none_or(|ps| Some(ps) == plot_size)
                && u.united_part_ids
                    .is_some_and(|parts| parts[idx] == fixture_id)
        })
        .map(|u| {
            (
                cat.preferred_english_name(&u.name, &u.alias_name)
                    .to_owned(),
                u.item_id,
            )
        })
}

fn export_interior_fixtures(
    doc: &PresetDocument,
    catalog: Option<&HousingCatalog>,
) -> Vec<MpFixture> {
    export_interior_fixtures_from(&doc.shell, &doc.interior.fixtures, catalog)
}

fn export_interior_fixtures_from(
    shell: &EstateShellConfig,
    f: &StoredHouseInterior,
    catalog: Option<&HousingCatalog>,
) -> Vec<MpFixture> {
    let mut out = Vec::new();
    let is_single = shell.size.is_single_room();
    let plot_size = ExteriorEntrance::plot_size_index(shell.size);
    let ground_lvl = "Ground Floor";
    let mut push_entry = |slot_kind: FixtureSlotKind, mp_type: &str, mp_level: &str, fid: u32| {
        if fid == 0 {
            return;
        }
        let Some((name, item_id)) = resolve_mp_interior_fixture(catalog, slot_kind, plot_size, fid)
        else {
            return;
        };
        if name.is_empty() && item_id == 0 {
            return;
        }
        out.push(MpFixture {
            kind: mp_type.to_owned(),
            name,
            level: mp_level.to_owned(),
            item_id,
            color: String::new(),
        });
    };

    push_entry(
        FixtureSlotKind::InteriorWall,
        "Wall",
        ground_lvl,
        f.ground_walls,
    );
    push_entry(
        FixtureSlotKind::InteriorFloor,
        "Floor",
        ground_lvl,
        f.ground_floor,
    );
    push_entry(
        FixtureSlotKind::Chandelier,
        "Light",
        ground_lvl,
        f.ground_chandelier,
    );

    if !is_single {
        if shell.size != HouseSize::Small {
            push_entry(
                FixtureSlotKind::InteriorWall,
                "Wall",
                "Upper Floor",
                f.top_walls,
            );
            push_entry(
                FixtureSlotKind::InteriorFloor,
                "Floor",
                "Upper Floor",
                f.top_floor,
            );
            push_entry(
                FixtureSlotKind::Chandelier,
                "Light",
                "Upper Floor",
                f.top_chandelier,
            );
        }
        push_entry(
            FixtureSlotKind::InteriorWall,
            "Wall",
            "Basement",
            f.cellar_walls,
        );
        push_entry(
            FixtureSlotKind::InteriorFloor,
            "Floor",
            "Basement",
            f.cellar_floor,
        );
        push_entry(
            FixtureSlotKind::Chandelier,
            "Light",
            "Basement",
            f.cellar_chandelier,
        );
        push_entry(
            FixtureSlotKind::InteriorWindow,
            "Window",
            "Main",
            u32::from(f.window_style),
        );
        push_entry(
            FixtureSlotKind::InteriorDoor,
            "Door",
            "Main",
            u32::from(f.door_style),
        );
    }

    let ren_id = if shell.renovation_row_id != 0 {
        shell.renovation_row_id
    } else {
        f.renovation_row_id
    };
    out.push(MpFixture {
        kind: "District".to_owned(),
        name: mp_interior_district_label(shell.district, ren_id).to_owned(),
        level: String::new(),
        item_id: 0,
        color: String::new(),
    });
    out
}

fn exterior_part_to_slot_and_label(kind: ExteriorFixtureKind) -> (FixtureSlotKind, &'static str) {
    match kind {
        ExteriorFixtureKind::Roof => (FixtureSlotKind::Roof, "Roof"),
        ExteriorFixtureKind::Wall => (FixtureSlotKind::ExteriorWall, "Exterior Wall"),
        ExteriorFixtureKind::Window => (FixtureSlotKind::ExteriorWindow, "Window"),
        ExteriorFixtureKind::Door => (FixtureSlotKind::ExteriorDoor, "Door"),
        ExteriorFixtureKind::RoofDecor => (FixtureSlotKind::RoofDeco, "Roof Decor"),
        ExteriorFixtureKind::WallDecor => (FixtureSlotKind::WallDeco, "Exterior Wall Decor"),
        ExteriorFixtureKind::Signboard => (FixtureSlotKind::Placard, "Placard"),
        ExteriorFixtureKind::Fence => (FixtureSlotKind::Fence, "Fence"),
    }
}

fn stain_to_mp_hex(stain: u8, catalog: Option<&HousingCatalog>) -> String {
    if stain == 0 || stain == u8::MAX {
        return String::new();
    }
    catalog
        .and_then(|cat| cat.stain_by_id(stain))
        .map(|s| {
            let [r, g, b] = s.srgb;
            format!("{r:02X}{g:02X}{b:02X}FF")
        })
        .unwrap_or_default()
}

fn export_exterior_fixtures(
    ext: &ExteriorSection,
    size: HouseSize,
    catalog: Option<&HousingCatalog>,
) -> Vec<MpFixture> {
    export_exterior_fixtures_from(&ext.fixtures, size, catalog)
}

fn export_exterior_fixtures_from(
    ext_fixtures: &StoredHouseExterior,
    size: HouseSize,
    catalog: Option<&HousingCatalog>,
) -> Vec<MpFixture> {
    let mut out = Vec::new();
    if let Some(cat) = catalog
        && let Some(united) = cat.active_united_exterior(ext_fixtures, size)
    {
        let united_stain = Some(ext_fixtures.part_stain(ExteriorFixtureKind::Wall))
            .filter(|&s| s != 0)
            .or_else(|| {
                ExteriorFixtureKind::ALL
                    .into_iter()
                    .map(|k| ext_fixtures.part_stain(k))
                    .find(|&s| s != 0)
            })
            .unwrap_or(0);
        out.push(MpFixture {
            kind: "Exterior Wall".to_owned(),
            name: cat
                .preferred_english_name(&united.name, &united.alias_name)
                .to_owned(),
            level: String::new(),
            item_id: united.item_id,
            color: stain_to_mp_hex(united_stain, Some(cat)),
        });
        return out;
    }

    for kind in ExteriorFixtureKind::ALL {
        let fixture_id = ext_fixtures.part_id(kind);
        if fixture_id == 0 {
            continue;
        }
        let (slot_kind, mp_type) = exterior_part_to_slot_and_label(kind);
        let (name, item_id) = catalog
            .and_then(|cat| {
                cat.fixture_by_id(slot_kind, fixture_id).map(|f| {
                    (
                        cat.preferred_english_name(&f.name, &f.alias_name)
                            .to_owned(),
                        f.item_id,
                    )
                })
            })
            .unwrap_or_default();
        if name.is_empty() && item_id == 0 {
            continue;
        }
        out.push(MpFixture {
            kind: mp_type.to_owned(),
            name,
            level: String::new(),
            item_id,
            color: stain_to_mp_hex(ext_fixtures.part_stain(kind), catalog),
        });
    }
    out
}

fn parse_mp_entrance_layout(raw: &str, size: HouseSize) -> ExteriorEntrance {
    let parsed = match raw
        .trim()
        .to_ascii_lowercase()
        .replace(['_', '-', ' '], "")
        .as_str()
    {
        "left" => ExteriorEntrance::FrontLeft,
        "right" => ExteriorEntrance::FrontRight,
        "farright" => ExteriorEntrance::FrontFarRight,
        "rightsidefront" | "rightfront" => ExteriorEntrance::RightSideFront,
        "rightsidecenter" | "rightcenter" => ExteriorEntrance::RightSideCenter,
        "leftsidecenter" | "leftcenter" => ExteriorEntrance::LeftSideCenter,
        "leftsidefront" | "leftfront" => ExteriorEntrance::LeftSideFront,
        _ => ExteriorEntrance::FrontCenter,
    };
    parsed.clamp_for_size(size)
}

fn external_makeplace_layout_ext(
    layout: &MpLayout,
    fallback_name: Option<&str>,
    catalog: Option<&HousingCatalog>,
) -> MiragePrismLayoutExt {
    let size = parse_mp_house_size(&layout.house_size);
    let name = fallback_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Imported Layout")
        .to_owned();
    let id = PresetId::from_name_slug(&name, None);
    let meta = PresetMetadata {
        id,
        name,
        description: String::new(),
        tags: Vec::new(),
        created_at_unix: 0,
        updated_at_unix: 0,
        source: Some(PresetSource::ImportedFile),
    };
    let (district, renovation_row_id, mut interior_fixtures) =
        import_interior_fixtures(&layout.interior_fixture, size, catalog);
    let ext_fix = import_exterior_fixtures(
        &layout.exterior_fixture,
        &layout.interior_fixture,
        district,
        size,
        catalog,
    );
    if catalog
        .and_then(|cat| cat.active_united_exterior(&ext_fix, size))
        .is_some()
    {
        interior_fixtures.window_style = ext_fix.windows_id as u16;
        interior_fixtures.window_stain = ext_fix.windows_stain;
        interior_fixtures.door_style = ext_fix.door_id as u16;
        interior_fixtures.door_stain = ext_fix.door_stain;
    }
    let entrance = layout
        .properties
        .get("entranceLayout")
        .and_then(Value::as_str)
        .map_or(ExteriorEntrance::FrontCenter, |raw| {
            parse_mp_entrance_layout(raw, size)
        });
    let atmosphere = AtmosphereSettings {
        light_level: parse_mp_light_level(layout.light_level),
        ..AtmosphereSettings::default()
    };
    let shell = EstateShellConfig {
        active_scope: if !size.is_single_room()
            && layout.interior_furniture.is_empty()
            && !layout.exterior_furniture.is_empty()
        {
            ZoneScope::Exterior
        } else {
            ZoneScope::Interior
        },
        size,
        district,
        renovation_row_id,
        territory_override: None,
    };
    let exterior = (!layout.exterior_furniture.is_empty()
        || !layout.exterior_fixture.is_empty()
        || !size.is_single_room())
    .then_some(MiragePrismExteriorExt {
        fixtures: ext_fix,
        entrance,
        surroundings: ExteriorSurroundings::MeadowStudio,
        plot_index: None,
        groups: Vec::new(),
    });
    MiragePrismLayoutExt {
        schema_version: PRESET_SCHEMA_VERSION,
        meta,
        shell,
        atmosphere,
        interior_fixtures,
        interior_groups: Vec::new(),
        exterior,
        cameras: Vec::new(),
        next_object_id: 1,
        next_group_id: 1,
    }
}

fn reconcile_house_size(ext: &mut MiragePrismLayoutExt, raw_size: &str) {
    if raw_size.trim().is_empty() {
        return;
    }
    let parsed = parse_mp_house_size(raw_size);
    if mp_house_size_label(parsed) != mp_house_size_label(ext.shell.size) {
        ext.shell.size = parsed;
        if parsed.is_single_room() {
            ext.shell.renovation_row_id = 0;
            ext.interior_fixtures.renovation_row_id = 0;
            ext.shell.active_scope = ZoneScope::Interior;
        }
    }
}

fn overlay_nonzero_interior_fixtures(dst: &mut StoredHouseInterior, src: &StoredHouseInterior) {
    for (target, value) in [
        (&mut dst.ground_walls, src.ground_walls),
        (&mut dst.ground_floor, src.ground_floor),
        (&mut dst.ground_chandelier, src.ground_chandelier),
        (&mut dst.top_walls, src.top_walls),
        (&mut dst.top_floor, src.top_floor),
        (&mut dst.top_chandelier, src.top_chandelier),
        (&mut dst.cellar_walls, src.cellar_walls),
        (&mut dst.cellar_floor, src.cellar_floor),
        (&mut dst.cellar_chandelier, src.cellar_chandelier),
    ] {
        if value != 0 {
            *target = value;
        }
    }
    if src.window_style != 0 {
        dst.window_style = src.window_style;
    }
    if src.door_style != 0 {
        dst.door_style = src.door_style;
    }
}

fn reconcile_interior_fixtures_ext(
    ext: &mut MiragePrismLayoutExt,
    layout: &MpLayout,
    cat: &HousingCatalog,
) {
    if layout.interior_fixture.is_empty() {
        return;
    }
    let (parsed_district, parsed_ren, parsed_interior) =
        import_interior_fixtures(&layout.interior_fixture, ext.shell.size, Some(cat));
    let current_label = mp_interior_district_label(ext.shell.district, ext.shell.renovation_row_id);
    if let Some(dist_fix) = layout
        .interior_fixture
        .iter()
        .find(|f| f.kind.trim().eq_ignore_ascii_case("district"))
    {
        let ext_name = dist_fix.name.trim();
        if !ext_name.is_empty() && !ext_name.eq_ignore_ascii_case(current_label) {
            if parse_mp_district(ext_name).is_some() {
                ext.shell.district = parsed_district;
                ext.shell.renovation_row_id = 0;
                ext.interior_fixtures.renovation_row_id = 0;
            } else if parsed_ren != 0 {
                ext.shell.renovation_row_id = parsed_ren;
                ext.interior_fixtures.renovation_row_id = parsed_ren;
            }
        }
    }
    if layout
        .interior_fixture
        .iter()
        .any(|f| !f.kind.trim().eq_ignore_ascii_case("district"))
    {
        overlay_nonzero_interior_fixtures(&mut ext.interior_fixtures, &parsed_interior);
    }
}

fn reconcile_exterior_fixtures_ext(
    ext: &mut MiragePrismLayoutExt,
    layout: &MpLayout,
    cat: &HousingCatalog,
) {
    if ext.shell.size.is_single_room() || layout.exterior_fixture.is_empty() {
        return;
    }
    let expected = ext
        .exterior
        .as_ref()
        .map(|ee| export_exterior_fixtures_from(&ee.fixtures, ext.shell.size, Some(cat)))
        .unwrap_or_default();
    if layout.exterior_fixture == expected {
        return;
    }
    let imported = import_exterior_fixtures(
        &layout.exterior_fixture,
        &layout.interior_fixture,
        ext.shell.district,
        ext.shell.size,
        Some(cat),
    );
    if cat
        .active_united_exterior(&imported, ext.shell.size)
        .is_some()
    {
        ext.interior_fixtures.window_style = imported.windows_id as u16;
        ext.interior_fixtures.window_stain = imported.windows_stain;
        ext.interior_fixtures.door_style = imported.door_id as u16;
        ext.interior_fixtures.door_stain = imported.door_stain;
    }
    ext.exterior.get_or_insert_with(Default::default).fixtures = imported;
}

fn reconcile_layout_ext(
    ext: &mut MiragePrismLayoutExt,
    layout: &MpLayout,
    catalog: Option<&HousingCatalog>,
) {
    reconcile_house_size(ext, &layout.house_size);
    if layout.light_level.is_some() {
        ext.atmosphere.light_level = parse_mp_light_level(layout.light_level);
    }
    if !ext.shell.size.is_single_room()
        && let Some(raw) = layout
            .properties
            .get("entranceLayout")
            .and_then(Value::as_str)
    {
        ext.exterior.get_or_insert_with(Default::default).entrance =
            parse_mp_entrance_layout(raw, ext.shell.size);
    }
    if !layout.interior_furniture.is_empty()
        && layout
            .interior_furniture
            .iter()
            .all(|f| !f.properties.contains_key(MIRAGE_PRISM_PROP_KEY))
    {
        ext.interior_groups.clear();
    }
    if !layout.exterior_furniture.is_empty()
        && layout
            .exterior_furniture
            .iter()
            .all(|f| !f.properties.contains_key(MIRAGE_PRISM_PROP_KEY))
        && let Some(ee) = &mut ext.exterior
    {
        ee.groups.clear();
    }
    if let Some(cat) = catalog {
        reconcile_interior_fixtures_ext(ext, layout, cat);
        reconcile_exterior_fixtures_ext(ext, layout, cat);
    }
}

fn layout_ext(
    layout: &MpLayout,
    fallback_name: Option<&str>,
    catalog: Option<&HousingCatalog>,
) -> Result<MiragePrismLayoutExt> {
    if let Some(value) = layout.properties.get(MIRAGE_PRISM_PROP_KEY) {
        anyhow::ensure!(
            value.get("meta").is_some() && value.get("shell").is_some(),
            "Incomplete miragePrism layout metadata"
        );
        let mut ext: MiragePrismLayoutExt =
            serde_json::from_value(value.clone()).context("Invalid miragePrism layout metadata")?;
        reconcile_layout_ext(&mut ext, layout, catalog);
        return Ok(ext);
    }
    Ok(external_makeplace_layout_ext(
        layout,
        fallback_name,
        catalog,
    ))
}

fn makeplace_to_document(
    layout: &MpLayout,
    fallback_name: Option<&str>,
    catalog: Option<&HousingCatalog>,
) -> Result<PresetDocument> {
    let mut ext = layout_ext(layout, fallback_name, catalog)?;

    let mut next_id = ext.next_object_id.max(1);
    let max_existing_grp = ext
        .interior_groups
        .iter()
        .chain(ext.exterior.iter().flat_map(|e| e.groups.iter()))
        .map(|g| g.id.0.get())
        .max()
        .unwrap_or(0);
    let mut next_grp = ext
        .next_group_id
        .max(max_existing_grp.saturating_add(1))
        .max(1);

    let mut interior_furniture = Vec::with_capacity(layout.interior_furniture.len());
    let mut interior_groups = ext.interior_groups;
    {
        let mut ctx = FurnitureImportCtx {
            scope: ZoneScope::Interior,
            inv_scale: FurnitureImportCtx::inv_scale_for(layout.interior_scale),
            catalog,
            next_id: &mut next_id,
            next_group_id: &mut next_grp,
            out: &mut interior_furniture,
            groups: &mut interior_groups,
        };
        import_furniture_list(&layout.interior_furniture, &mut ctx, None)?;
    }

    let mut exterior_furniture = Vec::with_capacity(layout.exterior_furniture.len());
    let mut exterior_groups = ext
        .exterior
        .as_mut()
        .map(|ee| std::mem::take(&mut ee.groups))
        .unwrap_or_default();
    {
        let mut ctx = FurnitureImportCtx {
            scope: ZoneScope::Exterior,
            inv_scale: FurnitureImportCtx::inv_scale_for(layout.exterior_scale),
            catalog,
            next_id: &mut next_id,
            next_group_id: &mut next_grp,
            out: &mut exterior_furniture,
            groups: &mut exterior_groups,
        };
        import_furniture_list(&layout.exterior_furniture, &mut ctx, None)?;
    }

    let exterior = if let Some(ee) = ext.exterior {
        Some(ExteriorSection {
            fixtures: ee.fixtures,
            entrance: ee.entrance,
            surroundings: ee.surroundings,
            plot_index: ee.plot_index,
            furniture: exterior_furniture,
            groups: exterior_groups,
        })
    } else if !exterior_furniture.is_empty() || !exterior_groups.is_empty() {
        Some(ExteriorSection {
            furniture: exterior_furniture,
            groups: exterior_groups,
            ..ExteriorSection::default()
        })
    } else {
        None
    };

    Ok(PresetDocument {
        format: PRESET_FORMAT_TAG.to_owned(),
        schema_version: PRESET_SCHEMA_VERSION,
        meta: ext.meta,
        shell: ext.shell,
        atmosphere: ext.atmosphere,
        interior: InteriorSection {
            fixtures: ext.interior_fixtures,
            furniture: interior_furniture,
            groups: interior_groups,
        },
        exterior,
        cameras: ext.cameras,
        next_object_id: next_id,
        next_group_id: next_grp,
    })
}

mod custom_design;
pub use custom_design::{
    decode_rmp_custom_design_value, is_rmp_custom_design_root, peek_rmp_custom_design_name,
};
mod furniture_import;
use furniture_import::{FurnitureImportCtx, import_furniture_list, parse_mp_hex_rgb};

fn resolve_fixture_id_from_mp(
    fix: &MpFixture,
    slot_kind: FixtureSlotKind,
    catalog: Option<&HousingCatalog>,
) -> u32 {
    catalog
        .and_then(|cat| {
            cat.fixture_by_item_id(slot_kind, fix.item_id)
                .or_else(|| cat.fixture_by_name(slot_kind, &fix.name))
                .map(|f| f.fixture_id)
        })
        .unwrap_or(0)
}

fn parse_mp_renovation_row(raw: &str, size: HouseSize) -> Option<u16> {
    let size_offset = match size {
        HouseSize::Small => 0,
        HouseSize::Medium => 1,
        HouseSize::Large => 2,
        HouseSize::Apartment | HouseSize::FcRoom => return None,
    };
    match raw.trim().to_ascii_lowercase().as_str() {
        "minimalist" => Some(16 + size_offset),
        "dark minimalist" => Some(19 + size_offset),
        _ => None,
    }
}

fn find_united_exterior<'a>(
    fix: &MpFixture,
    plot_size: Option<u8>,
    cat: &'a HousingCatalog,
) -> Option<&'a FixtureEntry> {
    let target = fix.name.trim();
    cat.fixtures_by_kind(FixtureSlotKind::UnitedExterior)
        .find(|u| {
            u.plot_size.is_none_or(|ps| Some(ps) == plot_size)
                && ((fix.item_id != 0 && u.item_id == fix.item_id)
                    || (!target.is_empty()
                        && (u.name.trim().eq_ignore_ascii_case(target)
                            || u.alias_name.trim().eq_ignore_ascii_case(target))))
        })
}

fn find_united_exterior_any_size<'a>(
    fix: &MpFixture,
    cat: &'a HousingCatalog,
) -> Option<&'a FixtureEntry> {
    let target = fix.name.trim();
    cat.fixtures_by_kind(FixtureSlotKind::UnitedExterior)
        .find(|u| {
            (fix.item_id != 0 && u.item_id == fix.item_id)
                || (!target.is_empty()
                    && (u.name.trim().eq_ignore_ascii_case(target)
                        || u.alias_name.trim().eq_ignore_ascii_case(target)))
        })
}

fn find_united_exterior_for_size<'a>(
    fix: &MpFixture,
    plot_size: Option<u8>,
    cat: &'a HousingCatalog,
) -> Option<&'a FixtureEntry> {
    if let Some(exact) = find_united_exterior(fix, plot_size, cat) {
        return Some(exact);
    }
    let target_ps = plot_size?;
    let any_parts = find_united_exterior_any_size(fix, cat)?.united_part_ids?;
    if any_parts[2] == 0 || any_parts[3] == 0 {
        return None;
    }
    let mut matches = cat
        .fixtures_by_kind(FixtureSlotKind::UnitedExterior)
        .filter(|u| {
            u.plot_size == Some(target_ps)
                && u.united_part_ids
                    .is_some_and(|p| p[2] == any_parts[2] && p[3] == any_parts[3])
        });
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

fn import_interior_fixtures(
    fixtures: &[MpFixture],
    size: HouseSize,
    catalog: Option<&HousingCatalog>,
) -> (HousingDistrict, u16, StoredHouseInterior) {
    let mut district = HousingDistrict::default();
    let mut renovation_row_id = 0u16;
    let mut interior = StoredHouseInterior::default();
    let plot_size = ExteriorEntrance::plot_size_index(size);

    for fix in fixtures {
        let kind_lc = fix.kind.trim().to_ascii_lowercase();
        if kind_lc == "district" {
            if let Some(d) = parse_mp_district(&fix.name) {
                district = d;
            } else if let Some(row_id) = parse_mp_renovation_row(&fix.name, size) {
                renovation_row_id = row_id;
                interior.renovation_row_id = row_id;
            } else if let Some(cat) = catalog {
                let target = fix.name.trim();
                if let Some(ren) = cat
                    .renovations_for_size(size)
                    .find(|r| r.name.trim().eq_ignore_ascii_case(target))
                {
                    renovation_row_id = ren.row_id;
                    interior.renovation_row_id = ren.row_id;
                }
            }
            continue;
        }
        let slot_kind = match kind_lc.as_str() {
            "wall" => FixtureSlotKind::InteriorWall,
            "floor" => FixtureSlotKind::InteriorFloor,
            "light" => FixtureSlotKind::Chandelier,
            "window" => FixtureSlotKind::InteriorWindow,
            "door" => FixtureSlotKind::InteriorDoor,
            _ => continue,
        };
        let mut fid = resolve_fixture_id_from_mp(fix, slot_kind, catalog);
        if fid == 0
            && let Some(cat) = catalog
            && matches!(
                slot_kind,
                FixtureSlotKind::InteriorWindow | FixtureSlotKind::InteriorDoor
            )
            && let Some(parts) = find_united_exterior(fix, plot_size, cat)
                .or_else(|| find_united_exterior_any_size(fix, cat))
                .and_then(|u| u.united_part_ids)
        {
            fid = if slot_kind == FixtureSlotKind::InteriorWindow {
                parts[2]
            } else {
                parts[3]
            };
        }
        if fid == 0 {
            continue;
        }
        let level_lc = fix.level.trim().to_ascii_lowercase();
        match (slot_kind, level_lc.as_str()) {
            (FixtureSlotKind::InteriorWall, "upper floor") => interior.top_walls = fid,
            (FixtureSlotKind::InteriorWall, "basement") => interior.cellar_walls = fid,
            (FixtureSlotKind::InteriorWall, _) => interior.ground_walls = fid,
            (FixtureSlotKind::InteriorFloor, "upper floor") => interior.top_floor = fid,
            (FixtureSlotKind::InteriorFloor, "basement") => interior.cellar_floor = fid,
            (FixtureSlotKind::InteriorFloor, _) => interior.ground_floor = fid,
            (FixtureSlotKind::Chandelier, "upper floor") => interior.top_chandelier = fid,
            (FixtureSlotKind::Chandelier, "basement") => interior.cellar_chandelier = fid,
            (FixtureSlotKind::Chandelier, _) => interior.ground_chandelier = fid,
            (FixtureSlotKind::InteriorWindow, _) => interior.window_style = fid as u16,
            (FixtureSlotKind::InteriorDoor, _) => interior.door_style = fid as u16,
            _ => {}
        }
    }

    (district, renovation_row_id, interior)
}

fn parse_mp_exterior_kind(kind: &str) -> Option<(ExteriorFixtureKind, FixtureSlotKind)> {
    match kind.trim().to_ascii_lowercase().as_str() {
        "roof" => Some((ExteriorFixtureKind::Roof, FixtureSlotKind::Roof)),
        "exterior wall" | "walls" | "wall" => {
            Some((ExteriorFixtureKind::Wall, FixtureSlotKind::ExteriorWall))
        }
        "window" | "windows" => {
            Some((ExteriorFixtureKind::Window, FixtureSlotKind::ExteriorWindow))
        }
        "door" | "doors" => Some((ExteriorFixtureKind::Door, FixtureSlotKind::ExteriorDoor)),
        "roof decor" => Some((ExteriorFixtureKind::RoofDecor, FixtureSlotKind::RoofDeco)),
        "exterior wall decor" | "wall decor" => {
            Some((ExteriorFixtureKind::WallDecor, FixtureSlotKind::WallDeco))
        }
        "placard" | "signboard" => Some((ExteriorFixtureKind::Signboard, FixtureSlotKind::Placard)),
        "fence" => Some((ExteriorFixtureKind::Fence, FixtureSlotKind::Fence)),
        _ => None,
    }
}

fn apply_united_exterior_with_color(
    out: &mut StoredHouseExterior,
    parts: [u32; 8],
    color: &str,
    cat: &HousingCatalog,
) {
    out.apply_united_parts(parts);
    if let Some(rgb) = parse_mp_hex_rgb(color)
        && let Some(stain) = cat.closest_stain_for_rgb(rgb)
    {
        for kind in ExteriorFixtureKind::ALL {
            out.set_part_stain(kind, stain);
        }
    }
}

fn resolve_exterior_part_id(
    fix: &MpFixture,
    slot_kind: FixtureSlotKind,
    plot_size: Option<u8>,
    cat: &HousingCatalog,
) -> u32 {
    let target = fix.name.trim();
    if fix.item_id == 0 && target.eq_ignore_ascii_case("empty") {
        return 0;
    }
    if fix.item_id != 0
        && let Some(entry) = cat.fixture_by_item_id(slot_kind, fix.item_id)
    {
        return entry.fixture_id;
    }
    if target.is_empty() {
        return 0;
    }
    cat.fixtures_by_kind(slot_kind)
        .find(|f| {
            f.plot_size.is_none_or(|ps| Some(ps) == plot_size)
                && (f.name.trim().eq_ignore_ascii_case(target)
                    || f.alias_name.trim().eq_ignore_ascii_case(target))
        })
        .or_else(|| cat.fixture_by_name(slot_kind, target))
        .map_or(0, |f| f.fixture_id)
}

fn import_exterior_fixtures(
    fixtures: &[MpFixture],
    interior_fixtures: &[MpFixture],
    district: HousingDistrict,
    size: HouseSize,
    catalog: Option<&HousingCatalog>,
) -> StoredHouseExterior {
    if size.is_single_room() {
        return StoredHouseExterior::default();
    }
    let Some(cat) = catalog else {
        return StoredHouseExterior::default();
    };
    let plot_size = ExteriorEntrance::plot_size_index(size);
    let mut out = cat.default_exterior_for(district, size);

    for fix in fixtures {
        let kind_lc = fix.kind.trim().to_ascii_lowercase();
        if matches!(
            kind_lc.as_str(),
            "exterior wall" | "walls" | "wall" | "roof" | "united exterior"
        ) && let Some(parts) =
            find_united_exterior_for_size(fix, plot_size, cat).and_then(|u| u.united_part_ids)
        {
            apply_united_exterior_with_color(&mut out, parts, &fix.color, cat);
            return out;
        }
    }

    let mut applied_any = false;
    for fix in fixtures {
        if fix.kind.trim().is_empty() {
            continue;
        }
        let Some((ext_kind, slot_kind)) = parse_mp_exterior_kind(&fix.kind) else {
            continue;
        };
        let fid = resolve_exterior_part_id(fix, slot_kind, plot_size, cat);
        if fid != 0 {
            out.set_part_id(ext_kind, fid);
            applied_any = true;
        }
        if let Some(rgb) = parse_mp_hex_rgb(&fix.color)
            && let Some(stain) = cat.closest_stain_for_rgb(rgb)
        {
            out.set_part_stain(ext_kind, stain);
        }
    }

    if !applied_any {
        for fix in interior_fixtures {
            if matches!(
                fix.kind.trim().to_ascii_lowercase().as_str(),
                "door" | "window"
            ) && let Some(parts) =
                find_united_exterior_for_size(fix, plot_size, cat).and_then(|u| u.united_part_ids)
            {
                apply_united_exterior_with_color(&mut out, parts, &fix.color, cat);
                return out;
            }
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    #[test]
    fn makeplace_quaternion_and_coordinate_roundtrip_match_plugin_convention() {
        for yaw in [0.0f32, 0.35, -0.75, PI * 0.5, -PI * 0.5, PI, -2.35] {
            let q = yaw_to_makeplace_quat(yaw);
            let recovered = makeplace_quat_to_yaw(q);
            let expected = normalize_yaw(yaw);
            let diff = normalize_yaw(recovered - expected).abs();
            assert!(
                diff < 1e-4,
                "yaw roundtrip mismatch for {yaw}: expected={expected}, got={recovered}"
            );
        }
    }

    #[test]
    fn encode_makeplace_contains_plugin_fields_and_roundtrips_losslessly() {
        let id = PresetId::new("mp-test").unwrap();
        let mut doc = PresetDocument::new_blank(
            id,
            "Sample MakePlace".to_owned(),
            HouseSize::Medium,
            HousingDistrict::Shirogane,
            1_700_000_000,
        );
        doc.shell.renovation_row_id = 5;
        doc.atmosphere.weather_id = Some(7);
        doc.atmosphere.eorzea_hour = 17.5;
        let obj_id = doc.allocate_object_id();
        doc.interior.furniture.push(PlacedObject {
            id: obj_id,
            catalog_id: 255,
            item_id: 20255,
            transform: Transform3D {
                pos: [1.5, 2.25, -3.5],
                rotation_rad: 1.25,
            },
            stain: 42,
            sgb_state: 2,
            label: "Reading Lamp".to_owned(),
            ..PlacedObject::default()
        });

        let json = encode_makeplace_json(&doc, None).unwrap();
        let val: Value = serde_json::from_str(&json).unwrap();
        assert_eq!(val["houseSize"], "Medium");
        assert_eq!(val["interiorScale"], 1.0);
        assert_eq!(val["exteriorScale"], 1.0);
        assert!(val["playerTransform"].is_object());
        assert!(val["interiorFixture"].is_array());
        assert!(val["exteriorFixture"].is_array());
        assert!(val["exteriorFurniture"].is_array());
        assert_eq!(val["interiorFurniture"][0]["itemId"], 20255);
        assert_eq!(val["interiorFurniture"][0]["transform"]["location"][0], 1.5);
        assert_eq!(
            val["interiorFurniture"][0]["transform"]["location"][1],
            -3.5
        );
        assert_eq!(
            val["interiorFurniture"][0]["transform"]["location"][2],
            2.25
        );

        let decoded = decode_preset_json(&json, None, None).unwrap();
        assert_eq!(decoded, doc);
    }

    #[test]
    fn minimalist_and_dark_minimalist_district_map_to_renovation_rows() {
        for (size, expected_min, expected_dark) in [
            (HouseSize::Small, 16u16, 19u16),
            (HouseSize::Medium, 17u16, 20u16),
            (HouseSize::Large, 18u16, 21u16),
        ] {
            let size_label = mp_house_size_label(size);
            for (district_name, expected_row) in [
                ("Minimalist", expected_min),
                ("Dark Minimalist", expected_dark),
            ] {
                let raw = format!(
                    r#"{{"houseSize":"{size_label}","interiorFixture":[{{"type":"District","name":"{district_name}","level":"","itemId":0}}]}}"#
                );
                let doc = decode_preset_json(
                    &raw,
                    Some("RenTest"),
                    Some(&HousingCatalog::from_furniture_and_pile_limits(
                        vec![],
                        vec![],
                    )),
                )
                .unwrap();
                assert_eq!(doc.shell.renovation_row_id, expected_row);
                assert_eq!(doc.interior.fixtures.renovation_row_id, expected_row);
            }
        }
        assert_eq!(
            parse_mp_renovation_row("Minimalist", HouseSize::Apartment),
            None
        );
    }

    #[test]
    fn light_level_and_entrance_layout_roundtrip_with_rmp_float_scale() {
        let raw_rmp = r#"{
            "lightLevel": 0.6,
            "houseSize": "Medium",
            "interiorFixture": [{"type": "District", "name": "Minimalist", "level": "", "itemId": 0}],
            "exteriorFixture": [],
            "interiorFurniture": [],
            "exteriorFurniture": [],
            "properties": {"entranceLayout": "Far Right"}
        }"#;
        let doc = decode_preset_json(
            raw_rmp,
            Some("RmpScale"),
            Some(&HousingCatalog::from_furniture_and_pile_limits(
                vec![],
                vec![],
            )),
        )
        .expect("decode float light");
        assert_eq!(doc.atmosphere.light_level, 2);
        assert_eq!(doc.shell.renovation_row_id, 17);
        assert_eq!(
            doc.exterior.as_ref().map(|e| e.entrance),
            Some(ExteriorEntrance::FrontFarRight)
        );

        let exported = encode_makeplace_json(&doc, None).expect("encode MP JSON");
        let val: Value = serde_json::from_str(&exported).expect("parse exported JSON");
        let light = val["lightLevel"].as_f64().expect("float lightLevel");
        assert!((light - 0.6).abs() < 1e-3);
        assert_eq!(
            val["properties"]["entranceLayout"].as_str(),
            Some("Far Right")
        );
        let district = val["interiorFixture"]
            .as_array()
            .and_then(|arr| arr.iter().find(|f| f["type"] == "District"))
            .and_then(|f| f["name"].as_str());
        assert_eq!(district, Some("Minimalist"));
    }

    #[test]
    fn yaw_to_makeplace_quat_eliminates_negative_zero() {
        for yaw in [0.0f32, -0.0, PI, -PI] {
            let q = yaw_to_makeplace_quat(yaw);
            for c in q {
                if c == 0.0 {
                    assert!(
                        !c.is_sign_negative(),
                        "negative zero in {q:?} for yaw={yaw}"
                    );
                }
            }
        }
        let doc = PresetDocument::new_blank(
            PresetId::new("zero-quat").unwrap(),
            "Zero Quat".to_owned(),
            HouseSize::Small,
            HousingDistrict::Mist,
            0,
        );
        let mut doc = doc;
        let obj_id = doc.allocate_object_id();
        doc.interior.furniture.push(PlacedObject {
            id: obj_id,
            catalog_id: 1,
            item_id: 101,
            transform: Transform3D {
                pos: [0.0; 3],
                rotation_rad: PI,
            },
            ..PlacedObject::default()
        });
        let json = encode_makeplace_json(&doc, None).unwrap();
        assert!(!json.contains("-0.0,"), "unexpected -0.0 in JSON:\n{json}");
        assert!(!json.contains("-0.0\n"), "unexpected -0.0 in JSON:\n{json}");
    }

    #[test]
    fn interior_fixtures_emit_expected_rmp_levels() {
        use crate::catalog::search::fold_text;

        let mut cat = HousingCatalog::from_furniture_and_pile_limits(vec![], vec![]);
        for (kind, id, item_id, name) in [
            (FixtureSlotKind::InteriorWall, 10, 1001, "Test Wall"),
            (FixtureSlotKind::InteriorFloor, 20, 1002, "Test Floor"),
            (FixtureSlotKind::Chandelier, 30, 1003, "Test Light"),
            (FixtureSlotKind::InteriorWindow, 40, 1004, "Test Window"),
            (FixtureSlotKind::InteriorDoor, 50, 1005, "Test Door"),
        ] {
            cat.fixtures.push(FixtureEntry {
                domain: ZoneScope::Interior,
                kind,
                fixture_id: id,
                item_id,
                plot_size: None,
                united_part_ids: None,
                dye_count: 0,
                icon_id: 0,
                name: name.to_owned(),
                alias_name: String::new(),
                name_folded: fold_text(name),
                alias_folded: String::new(),
                chosung: String::new(),
            });
        }

        let mut apt = PresetDocument::new_blank(
            PresetId::new("apt-fix").unwrap(),
            "Apt".to_owned(),
            HouseSize::Apartment,
            HousingDistrict::Mist,
            0,
        );
        apt.interior.fixtures.ground_walls = 10;
        apt.interior.fixtures.ground_floor = 20;
        apt.interior.fixtures.ground_chandelier = 30;
        let apt_fx = export_interior_fixtures(&apt, Some(&cat));
        for kind in ["Wall", "Floor", "Light"] {
            let f = apt_fx.iter().find(|x| x.kind == kind).expect(kind);
            assert_eq!(f.level, "Ground Floor", "Apartment {kind}");
        }

        let mut med = PresetDocument::new_blank(
            PresetId::new("med-fix").unwrap(),
            "Med".to_owned(),
            HouseSize::Medium,
            HousingDistrict::Mist,
            0,
        );
        med.interior.fixtures.window_style = 40;
        med.interior.fixtures.door_style = 50;
        let med_fx = export_interior_fixtures(&med, Some(&cat));
        for kind in ["Window", "Door"] {
            let f = med_fx.iter().find(|x| x.kind == kind).expect(kind);
            assert_eq!(f.level, "Main", "Medium {kind}");
        }
    }
}
