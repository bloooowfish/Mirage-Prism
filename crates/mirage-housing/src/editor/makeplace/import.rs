use anyhow::{Context, Result};
use serde_json::Value;

use crate::catalog::HousingCatalog;
use crate::catalog::types::FixtureSlotKind;
use crate::db::{StoredHouseExterior, StoredHouseInterior};
use crate::editor::document::{
    AtmosphereSettings, EstateShellConfig, ExteriorSection, InteriorSection, PRESET_FORMAT_TAG,
    PRESET_SCHEMA_VERSION, PresetDocument, PresetId, PresetMetadata, PresetSource,
};
use crate::housing_scene::ids::{
    ExteriorEntrance, ExteriorFixtureKind, ExteriorSurroundings, HouseSize, HousingDistrict,
    ZoneScope,
};

use super::codec::{
    find_united_exterior, find_united_exterior_for_size, mp_house_size_label,
    mp_interior_district_label, parse_mp_district, parse_mp_entrance_layout,
    parse_mp_exterior_kind, parse_mp_house_size, parse_mp_light_level, parse_mp_renovation_row,
    resolve_exterior_part_id, resolve_fixture_id_from_mp,
};
use super::export::export_exterior_fixtures_from;
use super::furniture_import::{FurnitureImportCtx, import_furniture_list, parse_mp_hex_rgb};
use super::wire::{
    MIRAGE_PRISM_PROP_KEY, MiragePrismExteriorExt, MiragePrismLayoutExt, MpFixture, MpLayout,
};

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

pub(in crate::editor) fn layout_ext(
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

pub(in crate::editor) fn makeplace_to_document(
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
    let mut exterior_furniture = Vec::with_capacity(layout.exterior_furniture.len());
    let mut exterior_groups = ext
        .exterior
        .as_mut()
        .map(|ee| std::mem::take(&mut ee.groups))
        .unwrap_or_default();

    for (scope, scale, items, out, groups) in [
        (
            ZoneScope::Interior,
            layout.interior_scale,
            &layout.interior_furniture,
            &mut interior_furniture,
            &mut interior_groups,
        ),
        (
            ZoneScope::Exterior,
            layout.exterior_scale,
            &layout.exterior_furniture,
            &mut exterior_furniture,
            &mut exterior_groups,
        ),
    ] {
        let mut ctx = FurnitureImportCtx {
            scope,
            inv_scale: FurnitureImportCtx::inv_scale_for(scale),
            catalog,
            next_id: &mut next_id,
            next_group_id: &mut next_grp,
            out,
            groups,
        };
        import_furniture_list(items, &mut ctx, None)?;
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
            && let Some(parts) = find_united_exterior(fix, plot_size, true, cat)
                .or_else(|| find_united_exterior(fix, plot_size, false, cat))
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

fn try_apply_united_exterior(
    fixtures: &[MpFixture],
    allowed_kinds: &[&str],
    plot_size: Option<u8>,
    cat: &HousingCatalog,
    out: &mut StoredHouseExterior,
) -> bool {
    for fix in fixtures {
        let kind_lc = fix.kind.trim().to_ascii_lowercase();
        if allowed_kinds.contains(&kind_lc.as_str())
            && let Some(parts) =
                find_united_exterior_for_size(fix, plot_size, cat).and_then(|u| u.united_part_ids)
        {
            apply_united_exterior_with_color(out, parts, &fix.color, cat);
            return true;
        }
    }
    false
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

    if try_apply_united_exterior(
        fixtures,
        &["exterior wall", "walls", "wall", "roof", "united exterior"],
        plot_size,
        cat,
        &mut out,
    ) {
        return out;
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
        try_apply_united_exterior(
            interior_fixtures,
            &["door", "window"],
            plot_size,
            cat,
            &mut out,
        );
    }

    out
}
