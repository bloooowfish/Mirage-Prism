use super::*;
use crate::catalog::types::{FurnitureEntry, MaterialChoiceEntry};
use crate::logging::{InputContext, InputDiagnostic};

struct FurnitureFailure {
    error: anyhow::Error,
    field: &'static str,
}

impl FurnitureFailure {
    fn at(field: &'static str) -> impl FnOnce(anyhow::Error) -> Self {
        move |error| Self { error, field }
    }
}

pub(super) fn import_furniture_list(
    items: &[MpFurniture],
    scope: ZoneScope,
    layout_scale: f32,
    catalog: Option<&HousingCatalog>,
    next_id: &mut u64,
    out: &mut Vec<PlacedObject>,
) -> Result<()> {
    let inv_scale = if layout_scale.is_finite() && layout_scale > 1e-5 {
        layout_scale.recip()
    } else {
        1.0
    };
    for (index, item) in items.iter().enumerate() {
        let object =
            import_single(item, scope, inv_scale, catalog, next_id).map_err(|failure| {
                let context = InputContext::new(
                    format!(
                        "{scope:?} furniture[{index}] itemId={} name={:?}",
                        item.item_id, item.name
                    ),
                    InputDiagnostic {
                        operation: "preset_resolve",
                        kind: "invalid_furniture",
                        field: Some(failure.field),
                        index: Some(index),
                        item_id: Some(item.item_id),
                    },
                );
                failure.error.context(context)
            })?;
        out.push(object);
        if !item.attachments.is_empty() {
            import_furniture_list(
                &item.attachments,
                scope,
                layout_scale,
                catalog,
                next_id,
                out,
            )
            .with_context(|| format!("{scope:?} furniture[{index}].attachments"))?;
        }
    }
    Ok(())
}

pub(super) fn parse_mp_hex_rgb(raw: &str) -> Option<[u8; 3]> {
    let hex = raw.trim().trim_start_matches('#');
    if !matches!(hex.len(), 6 | 8) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some([
        u8::from_str_radix(&hex[0..2], 16).ok()?,
        u8::from_str_radix(&hex[2..4], 16).ok()?,
        u8::from_str_radix(&hex[4..6], 16).ok()?,
    ])
}

fn resolve_entry<'a>(
    item: &MpFurniture,
    scope: ZoneScope,
    cat: &'a HousingCatalog,
) -> Result<&'a FurnitureEntry> {
    if item.item_id != 0 {
        return cat
            .furniture_by_item_id(scope, item.item_id)
            .with_context(|| format!("Unrecognized {scope:?} itemId {}", item.item_id));
    }
    let name = item.name.trim();
    let mut matches = cat.furniture_matching_name(scope, name);
    let entry = matches
        .next()
        .with_context(|| format!("Unknown furniture {name:?}"))?;
    anyhow::ensure!(
        matches.next().is_none(),
        "Ambiguous furniture name {name:?}"
    );
    Ok(entry)
}

fn item_stain(value: Option<&Value>, cat: &HousingCatalog) -> Result<u8> {
    let Some(value) = value else { return Ok(0) };
    if value.as_str() == Some("") {
        return Ok(0);
    }
    let rgb = value
        .as_str()
        .and_then(parse_mp_hex_rgb)
        .with_context(|| format!("Invalid color {value}"))?;
    cat.stains
        .iter()
        .find(|s| s.id != 0 && s.is_housing_applicable && s.srgb == rgb)
        .map(|s| s.id)
        .with_context(|| format!("Unknown housing color {value}"))
}

fn asset_token(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn item_material(value: Option<&Value>, cat: &HousingCatalog) -> Result<u16> {
    let Some(value) = value else { return Ok(0) };
    let find_name = |name: &str| -> Result<&MaterialChoiceEntry> {
        let token = asset_token(name);
        let mut matches = cat.material_choices.iter().filter(|m| {
            !token.is_empty()
                && [m.name.as_str(), m.alias_name.as_str()]
                    .into_iter()
                    .any(|n| asset_token(n) == token)
        });
        let entry = matches
            .next()
            .with_context(|| format!("Unknown material {value}"))?;
        anyhow::ensure!(matches.next().is_none(), "Ambiguous material {value}");
        Ok(entry)
    };
    let entry = if let Some(path) = value.as_str() {
        // Older ReMakePlace versions wrote the Unreal asset object path instead of BasicItem.
        let name = path.rsplit(['/', '.']).next().unwrap_or(path);
        find_name(name)?
    } else {
        let material: MpBasicItem = serde_json::from_value(value.clone())
            .with_context(|| format!("Invalid material {value}"))?;
        if material.item_id != 0 {
            cat.material_by_item_id(material.item_id)
                .with_context(|| format!("Unknown material {value}"))?
        } else {
            find_name(&material.name)?
        }
    };
    Ok(entry.vase_flower_row_id)
}

fn standard_transform(
    item: &MpFurniture,
    inv_scale: f32,
    precise: Option<Transform3D>,
) -> Transform3D {
    let [x, z, y] = item.transform.location;
    let mut result = Transform3D {
        pos: [x, y, z].map(|v| clean_zero(v * inv_scale)),
        rotation_rad: makeplace_quat_to_yaw(item.transform.rotation),
    };
    if let Some(precise) = precise.map(Transform3D::sanitized) {
        // The exporter removes sub-micro-unit noise; retain it only when this axis still matches.
        for (pos, original) in result.pos.iter_mut().zip(precise.pos) {
            if *pos == clean_zero(original) {
                *pos = original;
            }
        }
        let expected = yaw_to_makeplace_quat(precise.rotation_rad);
        let equivalent = |sign: f32| {
            item.transform
                .rotation
                .iter()
                .zip(expected)
                .all(|(actual, value)| (actual - value * sign).abs() <= 2.0 * f32::EPSILON)
        };
        if equivalent(1.0) || equivalent(-1.0) {
            result.rotation_rad = precise.rotation_rad;
        }
    }
    result
}

fn import_single(
    item: &MpFurniture,
    scope: ZoneScope,
    inv_scale: f32,
    catalog: Option<&HousingCatalog>,
    next_id: &mut u64,
) -> Result<PlacedObject, FurnitureFailure> {
    let ext: Option<MiragePrismFurnitureExt> = item
        .properties
        .get(MIRAGE_PRISM_PROP_KEY)
        .map(|value| {
            serde_json::from_value(value.clone()).context("Invalid miragePrism furniture metadata")
        })
        .transpose()
        .map_err(FurnitureFailure::at("miragePrism"))?;
    let resolved_id = ext
        .as_ref()
        .filter(|e| e.catalog_id != 0)
        .map(|e| e.catalog_id);
    let mut preserved_label: Option<String> = None;
    let (catalog_id, item_id, stain, material_item_key) = if let (Some(id), Some(ext)) =
        (resolved_id, ext.as_ref())
    {
        (id, item.item_id, ext.stain, ext.material_item_key)
    } else {
        let cat = catalog
            .context("Housing catalog is required for MakePlace items")
            .map_err(FurnitureFailure::at("catalog"))?;
        if item.item_id != 0
            && let Some(entry) = cat.furniture_by_item_id(scope, item.item_id)
        {
            (
                entry.catalog_id,
                entry.item_id,
                item_stain(item.properties.get("color"), cat)
                    .map_err(FurnitureFailure::at("color"))?,
                item_material(item.properties.get("material"), cat)
                    .map_err(FurnitureFailure::at("material"))?,
            )
        } else if item.item_id != 0 {
            // Keep items missing from the active client (e.g. regional/newer patches) as placeholders.
            let name = item.name.trim();
            if !name.is_empty() {
                preserved_label = Some(name.to_owned());
            }
            (
                0,
                item.item_id,
                item_stain(item.properties.get("color"), cat).unwrap_or(0),
                item_material(item.properties.get("material"), cat).unwrap_or(0),
            )
        } else {
            let entry = resolve_entry(item, scope, cat).map_err(FurnitureFailure::at("name"))?;
            (
                entry.catalog_id,
                entry.item_id,
                item_stain(item.properties.get("color"), cat)
                    .map_err(FurnitureFailure::at("color"))?,
                item_material(item.properties.get("material"), cat)
                    .map_err(FurnitureFailure::at("material"))?,
            )
        }
    };
    let ext = ext.unwrap_or_default();
    let label = if ext.label.trim().is_empty() {
        preserved_label.unwrap_or(ext.label)
    } else {
        ext.label
    };
    let raw_id = if ext.id == 0 { *next_id } else { ext.id };
    let id = ObjectId::new(raw_id)
        .context("Invalid zero object ID")
        .map_err(FurnitureFailure::at("id"))?;
    *next_id = (*next_id).max(raw_id.saturating_add(1));
    Ok(PlacedObject {
        id,
        catalog_id,
        item_id,
        transform: standard_transform(item, inv_scale, ext.transform),
        stain,
        material_item_key,
        sgb_state: ext.sgb_state,
        object_data: ext.object_data,
        group_id: ext.group_id,
        locked: ext.locked,
        hidden: ext.hidden,
        vfx_disabled: ext.vfx_disabled,
        label,
    })
}
