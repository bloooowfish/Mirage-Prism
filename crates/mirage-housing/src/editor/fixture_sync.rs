use crate::catalog::HousingCatalog;
use crate::editor::document::{ExteriorSection, PresetDocument};
use crate::housing_scene::ids::ZoneScope;

pub fn ensure_default_exterior_fixtures(
    doc: &mut PresetDocument,
    catalog: Option<&HousingCatalog>,
) {
    if doc.shell.size.is_single_room() {
        return;
    }
    if doc.shell.active_scope == ZoneScope::Exterior && doc.exterior.is_none() {
        doc.exterior = Some(ExteriorSection::default());
    }
    let Some(ext) = &mut doc.exterior else {
        return;
    };
    let Some(cat) = catalog else {
        return;
    };
    if cat
        .active_united_exterior(&ext.fixtures, doc.shell.size)
        .is_some()
    {
        return;
    }
    let fix = &mut ext.fixtures;
    if fix.roof_id != 0 && fix.walls_id != 0 && fix.windows_id != 0 && fix.door_id != 0 {
        return;
    }
    let def = cat.default_exterior_for(doc.shell.district, doc.shell.size);
    if fix.roof_id == 0 {
        fix.roof_id = def.roof_id;
    }
    if fix.walls_id == 0 {
        fix.walls_id = def.walls_id;
    }
    if fix.windows_id == 0 {
        fix.windows_id = def.windows_id;
    }
    if fix.door_id == 0 {
        fix.door_id = def.door_id;
    }
}

pub fn sync_united_interior_window_door(
    doc: &mut PresetDocument,
    catalog: Option<&HousingCatalog>,
) {
    if doc.shell.size.is_single_room() {
        return;
    }
    let (Some(cat), Some(ext)) = (catalog, doc.exterior.as_ref()) else {
        return;
    };
    if cat
        .active_united_exterior(&ext.fixtures, doc.shell.size)
        .is_some()
    {
        doc.interior.fixtures.window_style = ext.fixtures.windows_id as u16;
        doc.interior.fixtures.window_stain = ext.fixtures.windows_stain;
        doc.interior.fixtures.door_style = ext.fixtures.door_id as u16;
        doc.interior.fixtures.door_stain = ext.fixtures.door_stain;
    }
}

pub fn prepare_preset_for_switch(
    prev_scope: ZoneScope,
    doc: &mut PresetDocument,
    catalog: Option<&HousingCatalog>,
) {
    doc.shell.active_scope =
        if prev_scope == ZoneScope::Exterior && !doc.shell.size.is_single_room() {
            ZoneScope::Exterior
        } else {
            ZoneScope::Interior
        };
    ensure_default_exterior_fixtures(doc, catalog);
    sync_united_interior_window_door(doc, catalog);
}
