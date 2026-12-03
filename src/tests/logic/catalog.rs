use crate::assets::exd_fast::ExhLang;
use crate::assets::tex::{
    DecodedRgba8, RawTex, decode_tex_mip0_premul_rgba8, downscale_box_premul,
};
use crate::catalog::search::{CatalogQuery, extract_hangul_chosung, fold_text, search_furniture};
use crate::catalog::taxonomy::{RoleClassifyInput, classify_furniture_roles};
use crate::catalog::types::{FurnitureEntry, PlacementCategory, SpecialBehavior};
use crate::ui::icon_loader::{icon_hr1_path, icon_sd_path};

struct FurnitureSpec<'a> {
    catalog_id: u16,
    item_id: u32,
    name: &'a str,
    alias: &'a str,
    category: PlacementCategory,
    special: SpecialBehavior,
    dye_count: u8,
    sort_key: u16,
}

#[path = "makeplace_import.rs"]
mod makeplace_import;

fn make_furniture(spec: FurnitureSpec<'_>) -> FurnitureEntry {
    let domain = spec.category.scope();
    let role_mask = classify_furniture_roles(&RoleClassifyInput {
        domain,
        catalog_id: spec.catalog_id,
        category: spec.category,
        special: spec.special,
        has_sgb_light: false,
        has_lightshaft: false,
        name: spec.name,
        name_lang: ExhLang::None,
        alias_name: spec.alias,
        alias_lang: (!spec.alias.is_empty()).then_some(ExhLang::None),
    });
    FurnitureEntry {
        domain,
        catalog_id: spec.catalog_id,
        item_id: spec.item_id,
        model_key: spec.catalog_id,
        category: spec.category,
        sub_tags: crate::catalog::search::infer_furniture_sub_tags(
            spec.name,
            spec.alias,
            spec.special,
        ),
        role_mask,
        has_sgb_light: false,
        has_lightshaft: false,
        has_vfx: false,
        sgb_switch: Default::default(),
        special: spec.special,
        pile_limit_id: 0,
        dye_count: spec.dye_count,
        destroy_on_removal: matches!(spec.special, SpecialBehavior::Food),
        allow_storeroom: !matches!(spec.special, SpecialBehavior::NpcPermit { .. }),
        icon_id: 50_000 + u32::from(spec.catalog_id),
        sort_key: spec.sort_key,
        name: spec.name.to_owned(),
        description: format!("Description for {}", spec.name),
        alias_name: spec.alias.to_owned(),
        name_folded: fold_text(spec.name),
        alias_folded: fold_text(spec.alias),
        chosung: extract_hangul_chosung(spec.name),
    }
}

fn synthetic_tex(format_raw: u32, width: u16, height: u16, payload: &[u8]) -> Vec<u8> {
    let mut buf = vec![0u8; 80 + payload.len()];
    buf[0..4].copy_from_slice(&0x0020_0000u32.to_le_bytes()); // TEXTURE_TYPE2_D
    buf[4..8].copy_from_slice(&format_raw.to_le_bytes());
    buf[8..10].copy_from_slice(&width.to_le_bytes());
    buf[10..12].copy_from_slice(&height.to_le_bytes());
    buf[12..14].copy_from_slice(&1u16.to_le_bytes());
    buf[14] = 1;
    buf[15] = 1;
    buf[28..32].copy_from_slice(&80u32.to_le_bytes());
    buf[80..].copy_from_slice(payload);
    buf
}

#[test]
fn hangul_search_catalog_and_ui_agree_across_nfc_nfd_and_initials() {
    use crate::ui::editor::matches_folded_query;

    for (name, alias) in [("파티션 A42", "벽"), ("파티션 A42", "벽")] {
        let entry = make_furniture(FurnitureSpec {
            catalog_id: 10,
            item_id: 1010,
            name,
            alias,
            category: PlacementCategory::Floor,
            special: SpecialBehavior::None,
            dye_count: 0,
            sort_key: 0,
        });
        for text in [
            "파티션",
            "파티션",
            "ㅍㅌㅅ",
            "ᄑᄐᄉ",
            "ᄑᄐᄉ A42",
            "벽",
            "벽",
            "1010",
        ] {
            let query = CatalogQuery {
                text: text.to_owned(),
                ..Default::default()
            };
            assert_eq!(
                search_furniture(std::slice::from_ref(&entry), &query),
                [0],
                "{name} / {text}"
            );
            assert!(
                matches_folded_query(
                    &entry.name_folded,
                    &entry.alias_folded,
                    &entry.chosung,
                    "1010",
                    &fold_text(text)
                ),
                "{name} / {text}"
            );
        }
    }
}

#[test]
fn raw_tex_premul_decode_and_box_downscale() {
    assert_eq!(icon_hr1_path(52_431), "ui/icon/052000/052431_hr1.tex");
    assert_eq!(icon_sd_path(52_431), "ui/icon/052000/052431.tex");

    // Synthetic 2x2 BGRA8 (0x1450)
    let bgra_payload: [u8; 16] = [
        200, 100, 50, 128, // premul -> [25, 50, 100, 128]
        255, 128, 64, 0, // premul -> [0, 0, 0, 0]
        10, 20, 30, 255, // premul -> [30, 20, 10, 255]
        0, 255, 0, 255, // premul -> [0, 255, 0, 255]
    ];
    let bgra_bytes = synthetic_tex(0x1450, 2, 2, &bgra_payload);
    let parsed = RawTex::parse(&bgra_bytes).expect("parse synthetic BGRA8");
    assert_eq!((parsed.width, parsed.height, parsed.mip_levels), (2, 2, 1));
    let decoded = decode_tex_mip0_premul_rgba8(&bgra_bytes).expect("decode BGRA8");
    assert_eq!((decoded.width, decoded.height), (2, 2));
    assert_eq!(
        decoded.premul_rgba,
        vec![
            25, 50, 100, 128, //
            0, 0, 0, 0, //
            30, 20, 10, 255, //
            0, 255, 0, 255,
        ]
    );

    // Synthetic 2x1 B4G4R4A4 (0x1440)
    let mut b4_payload = Vec::new();
    b4_payload.extend_from_slice(&0x8F80u16.to_le_bytes());
    b4_payload.extend_from_slice(&0x0FFFu16.to_le_bytes());
    let b4_bytes = synthetic_tex(0x1440, 2, 1, &b4_payload);
    let b4_dec = decode_tex_mip0_premul_rgba8(&b4_bytes).expect("decode B4G4R4A4");
    assert_eq!((b4_dec.width, b4_dec.height), (2, 1));
    assert_eq!(b4_dec.premul_rgba, vec![136, 73, 0, 136, 0, 0, 0, 0]);

    // Box downscale 4x4 -> 2x2 across 4 distinct solid quadrants
    let mut quad_rgba = vec![0u8; 4 * 4 * 4];
    for y in 0..4usize {
        for x in 0..4usize {
            let color = match (x < 2, y < 2) {
                (true, true) => [200, 0, 0, 255],
                (false, true) => [0, 200, 0, 255],
                (true, false) => [0, 0, 200, 255],
                (false, false) => [100, 100, 100, 100],
            };
            let off = (y * 4 + x) * 4;
            quad_rgba[off..off + 4].copy_from_slice(&color);
        }
    }
    let src = DecodedRgba8 {
        width: 4,
        height: 4,
        premul_rgba: quad_rgba,
    };
    let down = downscale_box_premul(&src, 2, 2);
    assert_eq!((down.width, down.height), (2, 2));
    assert_eq!(
        down.premul_rgba,
        vec![
            200, 0, 0, 255, //
            0, 200, 0, 255, //
            0, 0, 200, 255, //
            100, 100, 100, 100,
        ]
    );
    assert_eq!(downscale_box_premul(&down, 2, 2), down);
}
