use crate::db::EstateRow;
use crate::scene::ids::{HouseSize, HousingDistrict, ZoneScope};

fn renovation_row_to_territory(row_id: u16) -> Option<u16> {
    match row_id {
        1 => Some(282),
        2 => Some(283),
        3 => Some(284),
        4 => Some(342),
        5 => Some(343),
        6 => Some(344),
        7 => Some(345),
        8 => Some(346),
        9 => Some(347),
        10 => Some(649),
        11 => Some(650),
        12 => Some(651),
        13 => Some(980),
        14 => Some(981),
        15 => Some(982),
        16 => Some(1249),
        17 => Some(1250),
        18 => Some(1251),
        19 => Some(1374),
        20 => Some(1375),
        21 => Some(1376),
        _ => None,
    }
}

pub(crate) fn apartment_territory(district_territory: u16) -> u16 {
    match district_territory {
        339 => 608,
        341 => 610,
        641 => 655,
        979 => 999,
        _ => 609,
    }
}

pub(crate) fn fc_room_territory(district_territory: u16) -> u16 {
    match district_territory {
        339 => 384,
        340 => 385,
        341 => 386,
        641 => 652,
        979 => 983,
        _ => 385,
    }
}

pub(crate) fn resolve_estate_territory(
    override_id: Option<u16>,
    estate: Option<&EstateRow>,
) -> u16 {
    if let Some(id) = override_id {
        return id;
    }
    let Some(estate) = estate else { return 1251 };
    if estate.is_apartment {
        return apartment_territory(estate.territory_type_id);
    }
    if let Some(id) = renovation_row_to_territory(estate.interior.renovation_row_id) {
        return id;
    }
    let first_row = match estate.territory_type_id {
        339 => 1,
        340 => 4,
        341 => 7,
        641 => 10,
        979 => 13,
        _ => 16,
    };
    let row = first_row + estate.plot_size.clamp(0, 2) as u16;
    renovation_row_to_territory(row)
        .expect("district fallback rows and sizes cover renovations 1 through 18")
}

pub(crate) fn resolve_shell_territory(
    override_id: Option<u16>,
    scope: ZoneScope,
    size: HouseSize,
    district: HousingDistrict,
    renovation_row_id: u16,
) -> u16 {
    let ward = district.ward_territory_id();
    if scope == ZoneScope::Exterior {
        return override_id
            .filter(|&id| HousingDistrict::from_ward_territory(id).is_some())
            .unwrap_or(ward);
    }
    if let Some(id) = override_id {
        return id;
    }
    match size {
        HouseSize::Apartment => apartment_territory(ward),
        HouseSize::FcRoom => fc_room_territory(ward),
        HouseSize::Small | HouseSize::Medium | HouseSize::Large => {
            if let Some(id) = renovation_row_to_territory(renovation_row_id) {
                return id;
            }
            let first_row = match district {
                HousingDistrict::Mist => 1,
                HousingDistrict::LavenderBeds => 4,
                HousingDistrict::Goblet => 7,
                HousingDistrict::Shirogane => 10,
                HousingDistrict::Empyreum => 13,
            };
            let size_offset = match size {
                HouseSize::Small => 0,
                HouseSize::Medium => 1,
                HouseSize::Large => 2,
                HouseSize::Apartment | HouseSize::FcRoom => 0,
            };
            renovation_row_to_territory(first_row + size_offset)
                .expect("district default rows cover renovations 1 through 15")
        }
    }
}
