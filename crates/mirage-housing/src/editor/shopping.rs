use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::catalog::HousingCatalog;
use crate::catalog::types::FixtureSlotKind;
use crate::editor::document::PresetDocument;
use crate::housing_scene::ids::{ExteriorFixtureKind, HouseSize, ZoneScope};
use crate::i18n::UiLanguage;

const TEAMCRAFT_IMPORT_BASE: &str = "https://ffxivteamcraft.com/import/";
const B64_ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ShoppingItemKind {
    Furniture,
    Fixture,
    Material,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShoppingItemRow {
    pub kind: ShoppingItemKind,
    pub catalog_id: u16,
    pub item_id: u32,
    pub stain: u8,
    pub count: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShoppingList {
    pub preset_name: String,
    pub scope: ZoneScope,
    pub items: Vec<ShoppingItemRow>,
    pub stains: BTreeMap<u8, u32>,
}

type ItemKey = (ShoppingItemKind, u16, u32, u8);

struct ShoppingCollector<'a> {
    catalog: Option<&'a HousingCatalog>,
    item_counts: BTreeMap<ItemKey, u32>,
    stain_counts: BTreeMap<u8, u32>,
}

impl<'a> ShoppingCollector<'a> {
    fn new(catalog: Option<&'a HousingCatalog>) -> Self {
        Self {
            catalog,
            item_counts: BTreeMap::new(),
            stain_counts: BTreeMap::new(),
        }
    }

    fn add_item(&mut self, kind: ShoppingItemKind, catalog_id: u16, item_id: u32, stain: u8) {
        *self
            .item_counts
            .entry((kind, catalog_id, item_id, stain))
            .or_default() += 1;
    }

    fn add_stain(&mut self, stain: u8) {
        if stain != 0 {
            *self.stain_counts.entry(stain).or_default() += 1;
        }
    }

    fn collect_furniture(&mut self, doc: &PresetDocument, scope: ZoneScope) {
        let objects = match scope {
            ZoneScope::Interior => doc.interior.furniture.as_slice(),
            ZoneScope::Exterior => doc
                .exterior
                .as_ref()
                .map_or(&[][..], |ext| ext.furniture.as_slice()),
        };
        for obj in objects {
            let item_id = if obj.item_id != 0 {
                obj.item_id
            } else {
                self.catalog
                    .and_then(|c| c.furniture_by_catalog(scope, obj.catalog_id))
                    .map_or(0, |e| e.item_id)
            };
            self.add_item(
                ShoppingItemKind::Furniture,
                obj.catalog_id,
                item_id,
                obj.stain,
            );
            self.add_stain(obj.stain);

            if obj.material_item_key != 0
                && let Some(mat) = self
                    .catalog
                    .and_then(|c| c.material_by_key(obj.material_item_key))
                && mat.item_id != 0
            {
                self.add_item(ShoppingItemKind::Material, 0, mat.item_id, 0);
            }

            if let Some(aq) = obj.object_data.aquarium.as_ref() {
                if aq.trim_item_id != 0 {
                    self.add_item(ShoppingItemKind::Material, 0, aq.trim_item_id, 0);
                }
                for &fish_item_id in &aq.fish_item_ids {
                    if fish_item_id != 0 {
                        self.add_item(ShoppingItemKind::Material, 0, fish_item_id, 0);
                    }
                }
            }
        }
    }

    fn collect_fixture_slot(&mut self, slot: FixtureSlotKind, fixture_id: u32, stain: u8) {
        if fixture_id != 0
            && let Some(entry) = self.catalog.and_then(|c| c.fixture_by_id(slot, fixture_id))
            && entry.item_id != 0
        {
            self.add_item(ShoppingItemKind::Fixture, 0, entry.item_id, stain);
        }
        self.add_stain(stain);
    }

    fn collect_interior_fixtures(&mut self, doc: &PresetDocument) {
        let f = &doc.interior.fixtures;
        self.collect_fixture_slot(FixtureSlotKind::InteriorWall, f.ground_walls, 0);
        self.collect_fixture_slot(FixtureSlotKind::InteriorFloor, f.ground_floor, 0);
        self.collect_fixture_slot(FixtureSlotKind::Chandelier, f.ground_chandelier, 0);

        if doc.shell.size.is_single_room() {
            return;
        }
        if doc.shell.size != HouseSize::Small {
            self.collect_fixture_slot(FixtureSlotKind::InteriorWall, f.top_walls, 0);
            self.collect_fixture_slot(FixtureSlotKind::InteriorFloor, f.top_floor, 0);
            self.collect_fixture_slot(FixtureSlotKind::Chandelier, f.top_chandelier, 0);
        }
        self.collect_fixture_slot(FixtureSlotKind::InteriorWall, f.cellar_walls, 0);
        self.collect_fixture_slot(FixtureSlotKind::InteriorFloor, f.cellar_floor, 0);
        self.collect_fixture_slot(FixtureSlotKind::Chandelier, f.cellar_chandelier, 0);
        self.collect_fixture_slot(
            FixtureSlotKind::InteriorWindow,
            u32::from(f.window_style),
            f.window_stain,
        );
        self.collect_fixture_slot(
            FixtureSlotKind::InteriorDoor,
            u32::from(f.door_style),
            f.door_stain,
        );
    }

    fn collect_exterior_fixtures(&mut self, doc: &PresetDocument) {
        if doc.shell.size.is_single_room() {
            return;
        }
        let Some(ext) = doc.exterior.as_ref() else {
            return;
        };
        if let Some(united) = self
            .catalog
            .and_then(|c| c.active_united_exterior(&ext.fixtures, doc.shell.size))
        {
            let united_stain = Some(ext.fixtures.part_stain(ExteriorFixtureKind::Wall))
                .filter(|&s| s != 0)
                .or_else(|| {
                    ExteriorFixtureKind::ALL
                        .into_iter()
                        .map(|k| ext.fixtures.part_stain(k))
                        .find(|&s| s != 0)
                })
                .unwrap_or(0);
            if united.item_id != 0 {
                self.add_item(ShoppingItemKind::Fixture, 0, united.item_id, united_stain);
            }
            self.add_stain(united_stain);
            return;
        }
        for kind in ExteriorFixtureKind::ALL {
            self.collect_fixture_slot(
                exterior_kind_to_slot(kind),
                ext.fixtures.part_id(kind),
                ext.fixtures.part_stain(kind),
            );
        }
    }

    fn finish(self, doc: &PresetDocument, scope: ZoneScope) -> ShoppingList {
        let items = self
            .item_counts
            .into_iter()
            .map(
                |((kind, catalog_id, item_id, stain), count)| ShoppingItemRow {
                    kind,
                    catalog_id,
                    item_id,
                    stain,
                    count,
                },
            )
            .collect();
        ShoppingList {
            preset_name: doc.meta.name.clone(),
            scope,
            items,
            stains: self.stain_counts,
        }
    }
}

const fn exterior_kind_to_slot(kind: ExteriorFixtureKind) -> FixtureSlotKind {
    match kind {
        ExteriorFixtureKind::Roof => FixtureSlotKind::Roof,
        ExteriorFixtureKind::Wall => FixtureSlotKind::ExteriorWall,
        ExteriorFixtureKind::Window => FixtureSlotKind::ExteriorWindow,
        ExteriorFixtureKind::Door => FixtureSlotKind::ExteriorDoor,
        ExteriorFixtureKind::RoofDecor => FixtureSlotKind::RoofDeco,
        ExteriorFixtureKind::WallDecor => FixtureSlotKind::WallDeco,
        ExteriorFixtureKind::Signboard => FixtureSlotKind::Placard,
        ExteriorFixtureKind::Fence => FixtureSlotKind::Fence,
    }
}

pub fn build_shopping_list(
    doc: &PresetDocument,
    scope: ZoneScope,
    catalog: Option<&HousingCatalog>,
) -> ShoppingList {
    let mut collector = ShoppingCollector::new(catalog);
    collector.collect_furniture(doc, scope);
    match scope {
        ZoneScope::Interior => collector.collect_interior_fixtures(doc),
        ZoneScope::Exterior => collector.collect_exterior_fixtures(doc),
    }
    collector.finish(doc, scope)
}

fn encode_base64_no_pad(input: &[u8]) -> String {
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0];
        let b1 = *chunk.get(1).unwrap_or(&0);
        let b2 = *chunk.get(2).unwrap_or(&0);
        out.push(B64_ALPHABET[usize::from(b0 >> 2)] as char);
        out.push(B64_ALPHABET[usize::from(((b0 & 0x03) << 4) | (b1 >> 4))] as char);
        if chunk.len() > 1 {
            out.push(B64_ALPHABET[usize::from(((b1 & 0x0F) << 2) | (b2 >> 6))] as char);
        }
        if chunk.len() > 2 {
            out.push(B64_ALPHABET[usize::from(b2 & 0x3F)] as char);
        }
    }
    out
}

pub fn encode_teamcraft_import(list: &ShoppingList, catalog: Option<&HousingCatalog>) -> String {
    let mut totals: BTreeMap<u32, u32> = BTreeMap::new();
    for row in &list.items {
        if row.item_id != 0 && row.count != 0 {
            *totals.entry(row.item_id).or_default() += row.count;
        }
    }
    if let Some(cat) = catalog {
        for (&stain_id, &qty) in &list.stains {
            if stain_id != 0
                && qty != 0
                && let Some(stain) = cat.stain_by_id(stain_id)
                && stain.item_id != 0
            {
                *totals.entry(stain.item_id).or_default() += qty;
            }
        }
    }
    if totals.is_empty() {
        return String::new();
    }
    let mut raw = String::new();
    for (idx, (item_id, qty)) in totals.into_iter().enumerate() {
        if idx > 0 {
            raw.push(';');
        }
        let _ = write!(raw, "{item_id},null,{qty}");
    }
    encode_base64_no_pad(raw.as_bytes())
}

pub fn teamcraft_import_url(
    list: &ShoppingList,
    catalog: Option<&HousingCatalog>,
) -> Option<String> {
    let encoded = encode_teamcraft_import(list, catalog);
    if encoded.is_empty() {
        None
    } else {
        Some(format!("{TEAMCRAFT_IMPORT_BASE}{encoded}"))
    }
}

fn char_display_width(ch: char) -> usize {
    if ch.is_control() || matches!(ch, '\u{200B}'..='\u{200F}' | '\u{FEFF}') {
        return 0;
    }
    match ch as u32 {
        0x1100..=0x115F
        | 0x2E80..=0x303E
        | 0x3041..=0x33FF
        | 0x3400..=0x4DBF
        | 0x4E00..=0x9FFF
        | 0xA960..=0xA97C
        | 0xAC00..=0xD7A3
        | 0xF900..=0xFAFF
        | 0xFE10..=0xFE6F
        | 0xFF01..=0xFF60
        | 0xFFE0..=0xFFE6
        | 0x20000..=0x2FFFF
        | 0x30000..=0x3FFFF => 2,
        _ => 1,
    }
}

fn display_width(text: &str) -> usize {
    text.chars().map(char_display_width).sum()
}

fn push_padded_cell(out: &mut String, text: &str, width: usize, align_right: bool) {
    let pad = width.saturating_sub(display_width(text));
    if align_right {
        for _ in 0..pad {
            out.push(' ');
        }
        out.push_str(text);
    } else {
        out.push_str(text);
        for _ in 0..pad {
            out.push(' ');
        }
    }
}

fn write_text_table(
    out: &mut String,
    title: &str,
    headers: &[&str],
    rows: &[Vec<String>],
    right: &[bool],
) {
    if rows.is_empty() {
        return;
    }
    let cols = headers.len();
    let mut widths: Vec<usize> = headers.iter().map(|h| display_width(h)).collect();
    for row in rows {
        for (idx, cell) in row.iter().enumerate().take(cols) {
            widths[idx] = widths[idx].max(display_width(cell));
        }
    }

    let _ = writeln!(out, "\n{title}");
    for (idx, header) in headers.iter().enumerate() {
        if idx > 0 {
            out.push_str(" | ");
        }
        push_padded_cell(out, header, widths[idx], *right.get(idx).unwrap_or(&false));
    }
    out.push('\n');
    for (idx, &w) in widths.iter().enumerate() {
        if idx > 0 {
            out.push_str("-+-");
        }
        for _ in 0..w {
            out.push('-');
        }
    }
    out.push('\n');
    for row in rows {
        for (idx, cell) in row.iter().enumerate().take(cols) {
            if idx > 0 {
                out.push_str(" | ");
            }
            push_padded_cell(out, cell, widths[idx], *right.get(idx).unwrap_or(&false));
        }
        out.push('\n');
    }
}

fn item_id_cell(item_id: u32) -> String {
    if item_id == 0 {
        "-".to_owned()
    } else {
        item_id.to_string()
    }
}

pub fn export_shopping_text_table(
    list: &ShoppingList,
    resolve_item: impl Fn(ShoppingItemKind, u16, u32) -> String,
    resolve_stain: impl Fn(u8) -> String,
) -> String {
    export_shopping_text_table_for_lang(list, UiLanguage::En, resolve_item, resolve_stain)
}

pub fn export_shopping_text_table_for_lang(
    list: &ShoppingList,
    lang: UiLanguage,
    resolve_item: impl Fn(ShoppingItemKind, u16, u32) -> String,
    resolve_stain: impl Fn(u8) -> String,
) -> String {
    let mut out = String::new();
    let scope_label = match list.scope {
        ZoneScope::Interior => lang.t("interchange.shopping_scope_interior"),
        ZoneScope::Exterior => lang.t("interchange.shopping_scope_exterior"),
    };
    let _ = writeln!(
        out,
        "{} — {} ({scope_label})",
        list.preset_name,
        lang.t("interchange.shopping_title")
    );

    let furniture_rows: Vec<Vec<String>> = list
        .items
        .iter()
        .filter(|r| r.kind == ShoppingItemKind::Furniture)
        .map(|row| {
            let stain = if row.stain == 0 {
                "-".to_owned()
            } else {
                resolve_stain(row.stain)
            };
            vec![
                resolve_item(row.kind, row.catalog_id, row.item_id),
                stain,
                row.count.to_string(),
                item_id_cell(row.item_id),
            ]
        })
        .collect();

    let fixture_rows: Vec<Vec<String>> = list
        .items
        .iter()
        .filter(|r| r.kind == ShoppingItemKind::Fixture)
        .map(|row| {
            let stain = if row.stain == 0 {
                "-".to_owned()
            } else {
                resolve_stain(row.stain)
            };
            vec![
                resolve_item(row.kind, row.catalog_id, row.item_id),
                stain,
                row.count.to_string(),
                item_id_cell(row.item_id),
            ]
        })
        .collect();

    let material_rows: Vec<Vec<String>> = list
        .items
        .iter()
        .filter(|r| r.kind == ShoppingItemKind::Material)
        .map(|row| {
            vec![
                resolve_item(row.kind, row.catalog_id, row.item_id),
                row.count.to_string(),
                item_id_cell(row.item_id),
            ]
        })
        .collect();

    let dye_rows: Vec<Vec<String>> = list
        .stains
        .iter()
        .map(|(&stain, &count)| vec![resolve_stain(stain), count.to_string()])
        .collect();

    if furniture_rows.is_empty()
        && fixture_rows.is_empty()
        && material_rows.is_empty()
        && dye_rows.is_empty()
    {
        let _ = writeln!(out, "\n{}", lang.t("interchange.shopping_empty"));
        return out;
    }

    let col_item = lang.t("interchange.shopping_col_item");
    let col_stain = lang.t("interchange.shopping_col_stain");
    let col_qty = lang.t("interchange.shopping_col_qty");
    let col_item_id = lang.t("interchange.shopping_col_item_id");
    let col_dye = lang.t("interchange.shopping_col_dye");

    write_text_table(
        &mut out,
        lang.t("interchange.shopping_section_furniture"),
        &[col_item, col_stain, col_qty, col_item_id],
        &furniture_rows,
        &[false, false, true, true],
    );
    write_text_table(
        &mut out,
        lang.t("interchange.shopping_section_fixtures"),
        &[col_item, col_stain, col_qty, col_item_id],
        &fixture_rows,
        &[false, false, true, true],
    );
    write_text_table(
        &mut out,
        lang.t("interchange.shopping_section_materials"),
        &[col_item, col_qty, col_item_id],
        &material_rows,
        &[false, true, true],
    );
    write_text_table(
        &mut out,
        lang.t("interchange.shopping_section_dyes"),
        &[col_dye, col_qty],
        &dye_rows,
        &[false, true],
    );

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::HousingCatalog;
    use crate::catalog::types::{
        AquariumFishCatalogEntry, AquariumTrimEntry, FixtureEntry, MaterialChoiceEntry, StainEntry,
    };
    use crate::editor::document::{ExteriorSection, PlacedObject, PresetDocument, PresetId};
    use crate::housing_scene::ids::{HousingDistrict, ObjectId};
    use crate::model::{AquariumObjectState, FurnitureObjectData, StoredHouseExterior};

    fn test_catalog() -> HousingCatalog {
        let mut cat = HousingCatalog::from_furniture_and_pile_limits(vec![], vec![]);
        cat.fixtures.push(FixtureEntry {
            domain: ZoneScope::Interior,
            kind: FixtureSlotKind::InteriorWall,
            fixture_id: 210,
            item_id: 41001,
            plot_size: None,
            united_part_ids: None,
            dye_count: 0,
            icon_id: 0,
            name: "Glade Interior Wall".to_owned(),
            alias_name: String::new(),
            name_folded: String::new(),
            alias_folded: String::new(),
            chosung: String::new(),
        });
        cat.fixtures.push(FixtureEntry {
            domain: ZoneScope::Exterior,
            kind: FixtureSlotKind::Roof,
            fixture_id: 310,
            item_id: 42001,
            plot_size: Some(0),
            united_part_ids: None,
            dye_count: 1,
            icon_id: 0,
            name: "Riviera Roof".to_owned(),
            alias_name: String::new(),
            name_folded: String::new(),
            alias_folded: String::new(),
            chosung: String::new(),
        });
        cat.add_test_stain(StainEntry {
            id: 5,
            shade: 0,
            sub_order: 0,
            item_id: 5729,
            srgb: [255, 255, 255],
            linear_rgb: [1.0, 1.0, 1.0],
            is_metallic: false,
            is_housing_applicable: true,
            name: "Snow White".to_owned(),
            alias_name: String::new(),
            name_folded: String::new(),
            alias_folded: String::new(),
            chosung: String::new(),
        });
        cat.add_test_vase_material(
            1,
            (0, 1),
            MaterialChoiceEntry {
                vase_flower_row_id: 77,
                sub_id: 1,
                flower_kind: 1,
                color_idx: 0,
                item_id: 16901,
                icon_id: 0,
                preview_picture_icon_id: None,
                name: "Oldrose".to_owned(),
                alias_name: String::new(),
                name_folded: String::new(),
                alias_folded: String::new(),
                chosung: String::new(),
            },
        );
        cat.aquarium_trims.push(AquariumTrimEntry {
            trim_id: 1,
            item_id: 28001,
            icon_id: 0,
            name: "Aquarium Trim".to_owned(),
            alias_name: String::new(),
            name_folded: String::new(),
            alias_folded: String::new(),
            chosung: String::new(),
        });
        cat.aquarium_fish.push(AquariumFishCatalogEntry {
            fish_id: 1,
            item_id: 29001,
            water_kind: 0,
            size: 1,
            model_key: 1,
            icon_id: 0,
            name: "Bronze Lake Trout".to_owned(),
            alias_name: String::new(),
            name_folded: String::new(),
            alias_folded: String::new(),
            chosung: String::new(),
        });
        cat
    }

    #[test]
    fn teamcraft_encoding_matches_known_format_and_merges_consumables() {
        let cat = test_catalog();
        let mut doc = PresetDocument::new_blank(
            PresetId::new("tea-house").unwrap(),
            "Tea House".to_owned(),
            HouseSize::Small,
            HousingDistrict::Mist,
            0,
        );
        doc.interior.fixtures.ground_walls = 210;
        doc.interior.fixtures.window_stain = 5;
        doc.interior.furniture.push(PlacedObject {
            id: ObjectId::new(1).unwrap(),
            catalog_id: 10,
            item_id: 15148,
            stain: 5,
            material_item_key: 77,
            object_data: FurnitureObjectData {
                aquarium: Some(AquariumObjectState {
                    trim_item_id: 28001,
                    water_param: 0,
                    fish_item_ids: [29001, 29001, 0, 0],
                    fish_params: [0; 4],
                }),
                ..FurnitureObjectData::default()
            },
            ..PlacedObject::default()
        });
        doc.interior.furniture.push(PlacedObject {
            id: ObjectId::new(2).unwrap(),
            catalog_id: 10,
            item_id: 15148,
            stain: 0,
            ..PlacedObject::default()
        });

        let list = build_shopping_list(&doc, ZoneScope::Interior, Some(&cat));
        // Furniture merged per (catalog_id, item_id, stain), plus fixture + vase + trim + fish.
        assert_eq!(list.stains.get(&5), Some(&2));
        let url = teamcraft_import_url(&list, Some(&cat)).unwrap();
        assert!(url.starts_with("https://ffxivteamcraft.com/import/"));
        assert!(!url.ends_with('='));

        // Verify unpadded base64 of the exact deterministic user example prefix.
        assert_eq!(
            encode_base64_no_pad(b"15148,null,2;28972,null,2"),
            "MTUxNDgsbnVsbCwyOzI4OTcyLG51bGwsMg"
        );
        // Verify single-char tail matches Teamcraft base64 without padding.
        assert_eq!(encode_base64_no_pad(b"1"), "MQ");
    }

    #[test]
    fn exterior_shopping_collects_fixtures_and_respects_single_room_gate() {
        let cat = test_catalog();
        let mut small = PresetDocument::new_blank(
            PresetId::new("yard").unwrap(),
            "Yard".to_owned(),
            HouseSize::Small,
            HousingDistrict::Mist,
            0,
        );
        small.exterior = Some(ExteriorSection {
            fixtures: StoredHouseExterior {
                roof_id: 310,
                roof_stain: 5,
                ..StoredHouseExterior::default()
            },
            ..ExteriorSection::default()
        });
        let ext_list = build_shopping_list(&small, ZoneScope::Exterior, Some(&cat));
        assert!(
            ext_list
                .items
                .iter()
                .any(|r| r.kind == ShoppingItemKind::Fixture && r.item_id == 42001 && r.count == 1)
        );
        assert_eq!(ext_list.stains.get(&5), Some(&1));

        let apt = PresetDocument::new_blank(
            PresetId::new("room").unwrap(),
            "Room".to_owned(),
            HouseSize::Apartment,
            HousingDistrict::Mist,
            0,
        );
        let apt_ext = build_shopping_list(&apt, ZoneScope::Exterior, Some(&cat));
        assert!(apt_ext.items.is_empty());
        assert!(teamcraft_import_url(&apt_ext, Some(&cat)).is_none());
    }

    #[test]
    fn text_table_localizes_and_aligns_cjk_columns() {
        let mut stains = BTreeMap::new();
        stains.insert(5, 2);
        let list = ShoppingList {
            preset_name: "Tea House".to_owned(),
            scope: ZoneScope::Interior,
            items: vec![
                ShoppingItemRow {
                    kind: ShoppingItemKind::Furniture,
                    catalog_id: 10,
                    item_id: 15148,
                    stain: 0,
                    count: 1,
                },
                ShoppingItemRow {
                    kind: ShoppingItemKind::Furniture,
                    catalog_id: 10,
                    item_id: 15148,
                    stain: 5,
                    count: 2,
                },
                ShoppingItemRow {
                    kind: ShoppingItemKind::Material,
                    catalog_id: 0,
                    item_id: 16901,
                    stain: 0,
                    count: 1,
                },
            ],
            stains,
        };
        let en = export_shopping_text_table(
            &list,
            |_, c, _| format!("Item #{c}"),
            |s| format!("Dye {s}"),
        );
        assert!(en.contains("Tea House — Shopping List (Interior)"));
        assert!(en.contains("[Furniture]"));
        assert!(en.contains("[Materials & Aquarium]"));
        assert!(en.contains("[Dyes]"));

        let ko = export_shopping_text_table_for_lang(
            &list,
            UiLanguage::Ko,
            |_, _, id| match id {
                15148 => "글레이드 칸막이벽".to_owned(),
                _ => "올드로즈".to_owned(),
            },
            |_| "스노우 화이트".to_owned(),
        );
        assert!(ko.contains("Tea House — 쇼핑 리스트 (실내)"));
        assert!(ko.contains("[가구]"));
        assert!(ko.contains("[소재 · 수조]"));
        assert!(ko.contains("[염료]"));
        // Verify CJK border lines align by display width across every line in the Furniture table.
        let furn_lines: Vec<&str> = ko
            .lines()
            .skip_while(|l| *l != "[가구]")
            .skip(1)
            .take(4)
            .collect();
        let widths: Vec<usize> = furn_lines.iter().map(|l| display_width(l)).collect();
        assert_eq!(widths[0], widths[1]);
        assert_eq!(widths[1], widths[2]);
        assert_eq!(widths[2], widths[3]);
    }
}
