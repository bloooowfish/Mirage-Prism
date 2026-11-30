use anyhow::{Context, Result};
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::catalog::HousingCatalog;
use crate::editor::designs::{CustomDesign, build_design_from_objects};
use crate::editor::document::{PlacedObject, PresetId, Transform3D};
use crate::housing_scene::ids::{ObjectId, ZoneScope};

use super::furniture_import::{
    FurnitureImportCtx, item_material, item_stain, resolve_entry_by_name,
};
use super::{MpTransform, clean_zero, makeplace_quat_to_yaw};

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawRmpCustomItem {
    name: String,
    item_id: u32,
    transform: MpTransform,
    properties: Value,
    attachments: Vec<RawRmpCustomItem>,
}

const MP_LAYOUT_KEYS: [&str; 5] = [
    "interiorFurniture",
    "exteriorFurniture",
    "houseSize",
    "interiorFixture",
    "exteriorFixture",
];

pub(crate) fn is_rmp_custom_design_root(obj: &Map<String, Value>) -> bool {
    if obj.contains_key("schema_version") && obj.contains_key("items") {
        return false;
    }
    if MP_LAYOUT_KEYS.iter().any(|k| obj.contains_key(*k)) {
        return false;
    }
    obj.contains_key("transform")
        && (obj.contains_key("itemId")
            || obj.contains_key("name")
            || obj.contains_key("attachments"))
}

fn extract_props(val: &Value) -> Map<String, Value> {
    if let Some(obj) = val.as_object() {
        return obj.clone();
    }
    let mut map = Map::new();
    if let Some(arr) = val.as_array() {
        for entry in arr {
            let Some(obj) = entry.as_object() else {
                continue;
            };
            let key = obj
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("key"))
                .and_then(|(_, v)| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let Some(key) = key else {
                continue;
            };
            let value = obj
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("value"))
                .map(|(_, v)| v.clone())
                .unwrap_or(Value::Null);
            map.insert(key.to_owned(), value);
        }
    }
    map
}

fn prop_ci<'a>(map: &'a Map<String, Value>, target: &str) -> Option<&'a Value> {
    map.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(target))
        .map(|(_, v)| v)
}

pub(crate) fn peek_rmp_custom_design_name(root: &Value, fallback_name: &str) -> String {
    let props = root
        .get("properties")
        .map(extract_props)
        .unwrap_or_default();
    if let Some(name) = prop_ci(&props, "designName")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return name.to_owned();
    }
    let trimmed = fallback_name.trim();
    if !trimmed.is_empty() {
        return trimmed.to_owned();
    }
    "Custom Design".to_owned()
}

fn parse_root_scale(props: &Map<String, Value>) -> f32 {
    let Some(val) = prop_ci(props, "scale") else {
        return 100.0;
    };
    let parsed = val
        .as_f64()
        .map(|n| n as f32)
        .or_else(|| val.as_str().and_then(|s| s.trim().parse::<f32>().ok()));
    match parsed {
        Some(v) if v.is_finite() && v > 1e-5 => v,
        _ => 100.0,
    }
}

fn flatten_custom_items<'a>(item: &'a RawRmpCustomItem, out: &mut Vec<&'a RawRmpCustomItem>) {
    out.push(item);
    for child in &item.attachments {
        flatten_custom_items(child, out);
    }
}

fn item_exists_in_scope(item: &RawRmpCustomItem, scope: ZoneScope, cat: &HousingCatalog) -> bool {
    if item.item_id != 0 {
        return cat.furniture_by_item_id(scope, item.item_id).is_some();
    }
    let name = item.name.trim();
    !name.is_empty() && cat.furniture_matching_name(scope, name).next().is_some()
}

fn detect_custom_design_scope(items: &[&RawRmpCustomItem], cat: &HousingCatalog) -> ZoneScope {
    let mut interior_hits = 0usize;
    let mut exterior_hits = 0usize;
    for item in items {
        if item_exists_in_scope(item, ZoneScope::Interior, cat) {
            interior_hits += 1;
        }
        if item_exists_in_scope(item, ZoneScope::Exterior, cat) {
            exterior_hits += 1;
        }
    }
    if exterior_hits > interior_hits {
        ZoneScope::Exterior
    } else {
        ZoneScope::Interior
    }
}

fn resolve_custom_item(
    index: usize,
    item: &RawRmpCustomItem,
    scope: ZoneScope,
    inv_scale: f32,
    catalog: &HousingCatalog,
) -> Result<PlacedObject> {
    let entry = if item.item_id != 0 {
        catalog
            .furniture_by_item_id(scope, item.item_id)
            .with_context(|| {
                format!(
                    "Unrecognized {scope:?} itemId {} ({:?}) at item[{index}]",
                    item.item_id, item.name
                )
            })?
    } else {
        resolve_entry_by_name(&item.name, scope, catalog)
            .with_context(|| format!("Unrecognized {scope:?} item at item[{index}]"))?
    };

    let props = extract_props(&item.properties);
    let stain = item_stain(prop_ci(&props, "color"), catalog)
        .with_context(|| format!("Invalid color at item[{index}]"))?;
    let material_item_key = item_material(prop_ci(&props, "material"), catalog)
        .with_context(|| format!("Invalid material at item[{index}]"))?;

    let [x, z, y] = item.transform.location;
    let transform = Transform3D {
        pos: [x, y, z].map(|v| clean_zero(v * inv_scale)),
        rotation_rad: makeplace_quat_to_yaw(item.transform.rotation),
    }
    .sanitized();

    let id = ObjectId::new(index as u64 + 1).expect("index + 1 is non-zero");
    Ok(PlacedObject {
        id,
        catalog_id: entry.catalog_id,
        item_id: entry.item_id,
        transform,
        stain,
        material_item_key,
        ..PlacedObject::default()
    })
}

pub(crate) fn decode_rmp_custom_design_value(
    root: &Value,
    id: PresetId,
    fallback_name: &str,
    now_ms: u64,
    catalog: &HousingCatalog,
) -> Result<CustomDesign> {
    let raw: RawRmpCustomItem =
        serde_json::from_value(root.clone()).context("Parsing ReMakePlace custom design JSON")?;
    let root_props = extract_props(&raw.properties);
    let inv_scale = FurnitureImportCtx::inv_scale_for(parse_root_scale(&root_props));
    let design_name = peek_rmp_custom_design_name(root, fallback_name);

    let mut flat = Vec::new();
    flatten_custom_items(&raw, &mut flat);
    let scope = detect_custom_design_scope(&flat, catalog);

    let mut objects = Vec::with_capacity(flat.len());
    for (index, item) in flat.iter().enumerate() {
        objects.push(resolve_custom_item(index, item, scope, inv_scale, catalog)?);
    }
    build_design_from_objects(id, design_name, scope, &objects, now_ms)
}
