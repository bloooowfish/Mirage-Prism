use crate::db::EstateRow;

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

pub(crate) fn resolve_estate_territory(
    override_id: Option<u16>,
    estate: Option<&EstateRow>,
) -> u16 {
    if let Some(id) = override_id {
        return id;
    }
    let Some(estate) = estate else { return 1251 };
    if estate.is_apartment {
        return match estate.territory_type_id {
            339 => 608,
            341 => 610,
            641 => 655,
            979 => 999,
            _ => 609,
        };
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
