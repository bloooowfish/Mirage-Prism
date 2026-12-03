use anyhow::Result;
use serde_json::{Map, Value};

use crate::catalog::HousingCatalog;
use crate::catalog::types::{FixtureSlotKind, SwitchPolarity};
use crate::db::{StoredHouseExterior, StoredHouseInterior};
use crate::editor::document::{
    EstateShellConfig, ExteriorSection, PRESET_SCHEMA_VERSION, PlacedObject, PresetDocument,
};
use crate::housing_scene::ids::{ExteriorEntrance, ExteriorFixtureKind, HouseSize, ZoneScope};

use super::codec::{
    clean_zero, exterior_part_to_slot_and_label, ffxiv_light_level_to_mp, mp_entrance_layout_label,
    mp_house_size_label, mp_interior_district_label, stain_to_mp_hex, yaw_to_makeplace_quat,
};
use super::wire::{
    MIRAGE_PRISM_PROP_KEY, MiragePrismExteriorExt, MiragePrismFurnitureExt, MiragePrismLayoutExt,
    MpBasicItem, MpFixture, MpFurniture, MpLayout, MpTransform,
};

pub(super) fn document_to_makeplace(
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

pub(crate) fn export_interior_fixtures(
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

fn export_exterior_fixtures(
    ext: &ExteriorSection,
    size: HouseSize,
    catalog: Option<&HousingCatalog>,
) -> Vec<MpFixture> {
    export_exterior_fixtures_from(&ext.fixtures, size, catalog)
}

pub(super) fn export_exterior_fixtures_from(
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
