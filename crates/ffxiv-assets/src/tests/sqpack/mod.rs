mod chara_equipment_parse;
mod direct_retail;

#[test]
fn exd_fast_game_assets_tables_match_physis_excel() {
    use std::collections::{BTreeMap, HashMap};

    use physis::Language;
    use physis::excel::Field;
    use physis::resource::SqPackResource;

    use crate::assets::GameAssets;
    use crate::tests::core_fixtures::game_dir;

    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let assets = GameAssets::open(game_dir()).expect("open GameAssets via exd_fast");
    let dir_str = game_dir().to_string_lossy().into_owned();
    let mut resource = SqPackResource::from_existing(&dir_str);

    let read_physis = |res: &mut SqPackResource, name: &str| {
        let exh = res.read_excel_sheet_header(name).expect(name);
        for lang in [Language::None, Language::English, Language::Japanese] {
            if exh.languages.contains(&lang)
                && let Ok(sheet) = res.read_excel_sheet(&exh, name, lang)
            {
                return sheet;
            }
        }
        let lang = *exh.languages.first().expect("sheet lang");
        res.read_excel_sheet(&exh, name, lang).expect(name)
    };

    let tt = read_physis(&mut resource, "TerritoryType");
    let mut expected_tt: HashMap<u16, String> = HashMap::new();
    for entry in tt.pages.iter().flat_map(|p| p.entries.iter()) {
        if let Some((_, row)) = entry.subrows.first()
            && let Ok(id) = u16::try_from(entry.id)
            && let Some(bg) = row.columns.get(1).and_then(Field::into_string)
            && !bg.is_empty()
        {
            expected_tt.insert(id, bg.to_string());
        }
    }
    assert_eq!(assets.territory_bg, expected_tt);

    let st = read_physis(&mut resource, "Stain");
    let mut expected_stain: HashMap<u8, [f32; 3]> = HashMap::new();
    for entry in st.pages.iter().flat_map(|p| p.entries.iter()) {
        if let Some((_, row)) = entry.subrows.first()
            && let Ok(id) = u8::try_from(entry.id)
            && id > 0
            && let Some(argb) = match row.columns.first() {
                Some(Field::UInt32(v)) => Some(*v),
                Some(Field::Int32(v)) if *v >= 0 => Some(*v as u32),
                Some(Field::UInt16(v)) => Some(u32::from(*v)),
                Some(Field::UInt8(v)) => Some(u32::from(*v)),
                _ => None,
            }
        {
            let r = ((argb >> 16) & 0xFF) as f32 / 255.0;
            let g = ((argb >> 8) & 0xFF) as f32 / 255.0;
            let b = (argb & 0xFF) as f32 / 255.0;
            expected_stain.insert(id, [r * r, g * g, b * b]);
        }
    }
    assert_eq!(assets.stain_linear_rgb, expected_stain);

    let w = read_physis(&mut resource, "Weather");
    let mut expected_w: BTreeMap<u16, String> = BTreeMap::new();
    for entry in w.pages.iter().flat_map(|p| p.entries.iter()) {
        if let Some((_, row)) = entry.subrows.first()
            && let Ok(id) = u16::try_from(entry.id)
            && id > 0
            && let Some(name) = row.columns.get(1).and_then(Field::into_string)
            && !name.is_empty()
        {
            expected_w.insert(id, name.to_string());
        }
    }
    assert_eq!(assets.weather_names, expected_w);
}
