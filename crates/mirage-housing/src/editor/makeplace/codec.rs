use anyhow::Result;

use crate::catalog::HousingCatalog;
use crate::catalog::types::{FixtureEntry, FixtureSlotKind};
use crate::editor::document::{PresetDocument, normalize_yaw, sanitize_finite};
use crate::housing_scene::ids::{
    ExteriorEntrance, ExteriorFixtureKind, HouseSize, HousingDistrict,
};

use super::export::document_to_makeplace;
use super::input::PresetInput;
use super::wire::MpFixture;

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

pub(in crate::editor) fn clean_zero(v: f32) -> f32 {
    let f = sanitize_finite(v, 0.0);
    if f.abs() < 1e-6 { 0.0 } else { f }
}

pub(crate) fn mp_house_size_label(size: HouseSize) -> &'static str {
    match size {
        HouseSize::Small => "Small",
        HouseSize::Medium => "Medium",
        HouseSize::Large => "Large",
        HouseSize::Apartment | HouseSize::FcRoom => "Apartment",
    }
}

pub(super) fn parse_mp_house_size(raw: &str) -> HouseSize {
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

pub(super) fn mp_interior_district_label(
    district: HousingDistrict,
    renovation_row_id: u16,
) -> &'static str {
    match renovation_row_id {
        16..=18 => "Minimalist",
        19..=21 => "Dark Minimalist",
        _ => mp_district_label(district),
    }
}

pub(super) fn mp_entrance_layout_label(entrance: ExteriorEntrance) -> &'static str {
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

pub(super) fn parse_mp_entrance_layout(raw: &str, size: HouseSize) -> ExteriorEntrance {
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

pub(super) fn ffxiv_light_level_to_mp(level: u8) -> f32 {
    let clamped = f32::from(level.min(5));
    ((1.0 - clamped / 5.0) * 1000.0).round() / 1000.0
}

pub(super) fn parse_mp_light_level(raw: Option<f32>) -> u8 {
    let Some(v) = raw.filter(|v| v.is_finite()) else {
        return 0;
    };
    if v <= 1.0 {
        ((1.0 - v.clamp(0.0, 1.0)) * 5.0).round() as u8
    } else {
        (v.round() as u8).min(5)
    }
}

pub(super) fn parse_mp_district(raw: &str) -> Option<HousingDistrict> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "mist" => Some(HousingDistrict::Mist),
        "lavender beds" | "lavender_beds" => Some(HousingDistrict::LavenderBeds),
        "goblet" | "the goblet" => Some(HousingDistrict::Goblet),
        "shirogane" => Some(HousingDistrict::Shirogane),
        "empyreum" => Some(HousingDistrict::Empyreum),
        _ => None,
    }
}

pub(crate) fn parse_mp_renovation_row(raw: &str, size: HouseSize) -> Option<u16> {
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

pub(super) fn exterior_part_to_slot_and_label(
    kind: ExteriorFixtureKind,
) -> (FixtureSlotKind, &'static str) {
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

pub(super) fn parse_mp_exterior_kind(kind: &str) -> Option<(ExteriorFixtureKind, FixtureSlotKind)> {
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

pub(in crate::editor) fn stain_to_mp_hex(stain: u8, catalog: Option<&HousingCatalog>) -> String {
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

pub(super) fn resolve_fixture_id_from_mp(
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

pub(super) fn find_united_exterior<'a>(
    fix: &MpFixture,
    plot_size: Option<u8>,
    match_plot_size: bool,
    cat: &'a HousingCatalog,
) -> Option<&'a FixtureEntry> {
    let target = fix.name.trim();
    cat.fixtures_by_kind(FixtureSlotKind::UnitedExterior)
        .find(|u| {
            (!match_plot_size || u.plot_size.is_none_or(|ps| Some(ps) == plot_size))
                && ((fix.item_id != 0 && u.item_id == fix.item_id)
                    || (!target.is_empty()
                        && (u.name.trim().eq_ignore_ascii_case(target)
                            || u.alias_name.trim().eq_ignore_ascii_case(target))))
        })
}

pub(super) fn find_united_exterior_for_size<'a>(
    fix: &MpFixture,
    plot_size: Option<u8>,
    cat: &'a HousingCatalog,
) -> Option<&'a FixtureEntry> {
    if let Some(exact) = find_united_exterior(fix, plot_size, true, cat) {
        return Some(exact);
    }
    let target_ps = plot_size?;
    let any_parts = find_united_exterior(fix, plot_size, false, cat)?.united_part_ids?;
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

pub(super) fn resolve_exterior_part_id(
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
