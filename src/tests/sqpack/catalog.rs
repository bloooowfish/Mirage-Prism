use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::assets::exd_fast::{ExhLang, detect_available_languages};
use crate::assets::tex::downscale_box_premul;
use crate::assets::{FastSqPack, GameAssets};
use crate::catalog::search::{CatalogQuery, CatalogSort};
use crate::catalog::types::{CatalogRole, FixtureSlotKind, FurnitureSubTags, SpecialBehavior};
use crate::catalog::{
    CatalogLoadState, CatalogLoader, HousingCatalog, select_alias_language, select_default_language,
};
use crate::housing_scene::ids::ZoneScope;
use crate::tests::fixtures::game_dir;
use crate::ui::icon_loader::decode_icon_rgba8;

fn poll_loader_ready(
    loader: &mut CatalogLoader,
    expected_req: Option<ExhLang>,
) -> Arc<HousingCatalog> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match loader.poll() {
            CatalogLoadState::Ready(cat) => return Arc::clone(cat),
            CatalogLoadState::Failed(err) => panic!("CatalogLoader failed: {err}"),
            CatalogLoadState::Loading { requested_lang } => {
                assert_eq!(*requested_lang, expected_req);
                assert!(Instant::now() < deadline, "CatalogLoader timed out");
                std::thread::sleep(Duration::from_millis(5));
            }
            CatalogLoadState::Idle => panic!("CatalogLoader unexpectedly Idle"),
        }
    }
}

fn assert_furniture_and_yard(catalog: &HousingCatalog, fast: &FastSqPack) {
    let indoor_count = catalog
        .furniture
        .iter()
        .filter(|e| e.domain == ZoneScope::Interior)
        .count();
    let yard_count = catalog
        .furniture
        .iter()
        .filter(|e| e.domain == ZoneScope::Exterior)
        .count();
    assert_eq!(indoor_count, 1_733, "7.58 indoor furniture count");
    assert_eq!(yard_count, 379, "7.58 outdoor yard object count");

    for entry in &catalog.furniture {
        assert!(!entry.name.is_empty());
        assert!(entry.model_key > 0 && entry.item_id > 0 && entry.icon_id > 0);
        if catalog.alias_lang.is_some() {
            assert!(!entry.alias_name.is_empty());
        }
    }

    let permit = catalog
        .furniture_by_catalog(ZoneScope::Interior, 686)
        .expect("junkmonger permit cat 686");
    assert_eq!(
        permit.special,
        SpecialBehavior::NpcPermit { npc_list_id: 10 }
    );
    assert!(!permit.allow_storeroom);
    assert!(!permit.description.is_empty());

    let aqua = catalog
        .furniture_by_catalog(ZoneScope::Interior, 456)
        .expect("tier 4 aquarium cat 456");
    assert_eq!(aqua.special, SpecialBehavior::Aquarium { tier: 4 });
    assert!(aqua.allow_storeroom);
    assert!(fast.exists(&aqua.sgb_path()));

    let meal = catalog
        .furniture
        .iter()
        .find(|e| e.special == SpecialBehavior::Food)
        .expect("expected at least one meal item");
    assert!(meal.destroy_on_removal);

    assert_eq!(
        catalog
            .furniture_by_catalog(ZoneScope::Interior, 220)
            .expect("vase 220")
            .special,
        SpecialBehavior::MaterialSlot { vase_kind: 1 }
    );
    assert_eq!(
        catalog
            .furniture_by_catalog(ZoneScope::Interior, 1538)
            .expect("painting 1538")
            .special,
        SpecialBehavior::MaterialSlot { vase_kind: 2 }
    );

    let sample_yard = catalog
        .furniture
        .iter()
        .find(|e| e.domain == ZoneScope::Exterior)
        .expect("at least one yard object");
    assert!(fast.exists(&sample_yard.sgb_path()));
}

fn assert_fixtures_and_stains(catalog: &HousingCatalog) {
    let walls = catalog
        .fixtures_by_kind(FixtureSlotKind::InteriorWall)
        .count();
    let floors = catalog
        .fixtures_by_kind(FixtureSlotKind::InteriorFloor)
        .count();
    let chandeliers = catalog
        .fixtures_by_kind(FixtureSlotKind::Chandelier)
        .count();
    assert_eq!(
        walls + floors + chandeliers,
        180,
        "7.58 HousingInterior count"
    );

    let windows: Vec<_> = catalog
        .fixtures_by_kind(FixtureSlotKind::InteriorWindow)
        .collect();
    let doors: Vec<_> = catalog
        .fixtures_by_kind(FixtureSlotKind::InteriorDoor)
        .collect();
    assert_eq!(windows.len(), 15, "7.58 standalone interior window count");
    assert_eq!(doors.len(), 15, "7.58 standalone interior door count");
    for fixture in windows.iter().chain(doors.iter()) {
        assert_eq!(fixture.domain, ZoneScope::Interior);
        assert!(
            !fixture.name.is_empty(),
            "unnamed fixture {}",
            fixture.fixture_id
        );
        assert!(fixture.item_id > 0 && fixture.icon_id > 0);
        assert!(!fixture.name_folded.is_empty());
        let _ = (
            fixture.plot_size,
            fixture.dye_count,
            &fixture.alias_name,
            &fixture.alias_folded,
            &fixture.chosung,
        );
    }

    assert_eq!(
        catalog
            .fixtures_by_kind(FixtureSlotKind::ExteriorWindow)
            .count(),
        15
    );
    assert_eq!(
        catalog
            .fixtures_by_kind(FixtureSlotKind::ExteriorDoor)
            .count(),
        15
    );
    for ext_kind in [
        FixtureSlotKind::Roof,
        FixtureSlotKind::ExteriorWall,
        FixtureSlotKind::RoofDeco,
        FixtureSlotKind::WallDeco,
        FixtureSlotKind::Placard,
        FixtureSlotKind::Fence,
        FixtureSlotKind::UnitedExterior,
    ] {
        assert!(
            catalog.fixtures_by_kind(ext_kind).next().is_some(),
            "expected exterior fixtures for {ext_kind:?}"
        );
    }

    assert_eq!(catalog.stains.len(), 110, "7.58 housing stain count");
    assert_eq!(catalog.stains[0].id, 0);
    assert_eq!(
        catalog.stain_by_id(0).expect("stain 0").linear_rgb,
        [1.0, 1.0, 1.0]
    );
    let red = catalog.stain_by_id(31).expect("stain 31");
    assert!(!red.is_metallic && red.is_housing_applicable && red.srgb[0] > red.srgb[2]);
    for stain in &catalog.stains {
        assert_eq!(stain.name, stain.name.trim());
        assert!(!stain.name.is_empty() && !stain.name_folded.is_empty());
        let _ = (
            stain.item_id,
            &stain.alias_name,
            &stain.alias_folded,
            &stain.chosung,
        );
    }
}

fn assert_aquarium_vase_renovation_and_presets(catalog: &HousingCatalog) {
    assert_eq!(catalog.aquarium_fish.len(), 263, "7.58 aquarium fish count");
    assert_eq!(
        catalog.aquarium_waters.len(),
        2,
        "7.58 aquarium water count"
    );
    assert_eq!(catalog.aquarium_trims.len(), 6, "7.58 aquarium trim count");
    for fish in &catalog.aquarium_fish {
        assert!(fish.fish_id > 0 && fish.item_id > 0 && fish.model_key > 0 && fish.icon_id > 0);
        assert!(matches!(fish.water_kind, 1 | 2) && matches!(fish.size, 1..=4));
        assert!(!fish.name.is_empty());
        let _ = (
            &fish.alias_name,
            &fish.name_folded,
            &fish.alias_folded,
            &fish.chosung,
        );
    }
    for trim in &catalog.aquarium_trims {
        assert_eq!(catalog.trim_id_for_item(trim.item_id), Some(trim.trim_id));
        assert!(trim.icon_id > 0 && !trim.name.is_empty());
        let _ = (
            &trim.alias_name,
            &trim.name_folded,
            &trim.alias_folded,
            &trim.chosung,
        );
    }
    assert_eq!(catalog.trim_id_for_item(0), None);
    assert_renovations(catalog);
    assert_vases_and_presets(catalog);
}

fn assert_renovations(catalog: &HousingCatalog) {
    assert_eq!(
        catalog.renovations.len(),
        21,
        "7.58 HousingRenovation count"
    );
    assert_eq!(catalog.renovations[0].row_id, 1);
    assert_eq!(catalog.renovations[20].row_id, 21);
    for reno in &catalog.renovations {
        assert!(reno.territory_id > 0 && reno.icon_id >= 82_101 && !reno.name.is_empty());
        assert!(reno.house_size.is_some());
        let _ = &reno.description;
    }
    for sz in [
        crate::housing_scene::ids::HouseSize::Small,
        crate::housing_scene::ids::HouseSize::Medium,
        crate::housing_scene::ids::HouseSize::Large,
    ] {
        assert_eq!(
            catalog.renovations_for_size(sz).count(),
            7,
            "7.58 renovations_for_size({sz:?})"
        );
    }
}

fn assert_vases_and_presets(catalog: &HousingCatalog) {
    let flowers = catalog.material_choices_for_vase(1);
    let paintings = catalog.material_choices_for_vase(2);
    let wallpapers = catalog.material_choices_for_vase(3);
    assert!(
        flowers.len() > 200 && paintings.len() > 300,
        "flowers={}, paintings={}, wallpapers={}, total_choices={}",
        flowers.len(),
        paintings.len(),
        wallpapers.len(),
        catalog.material_choices.len()
    );
    assert_eq!(wallpapers.len(), 66, "blank partition wallpapers");
    let missing_previews: Vec<_> = paintings
        .iter()
        .filter(|p| p.preview_picture_icon_id.is_none())
        .map(|p| (p.vase_flower_row_id, p.sub_id, p.item_id, p.name.as_str()))
        .collect();
    assert!(
        missing_previews.is_empty(),
        "paintings missing preview ({}/{}): {:?}",
        missing_previews.len(),
        paintings.len(),
        &missing_previews[..missing_previews.len().min(5)]
    );
    assert!(flowers.iter().all(|f| f.preview_picture_icon_id.is_none()));
    for kind in 4..=7u8 {
        assert!(!catalog.material_choices_for_vase(kind).is_empty());
    }
    assert!(catalog.material_choices_for_vase(0).is_empty());
    if let Some(p) = paintings.first() {
        let _ = (
            p.sub_id,
            p.flower_kind,
            p.color_idx,
            p.item_id,
            p.icon_id,
            &p.name,
            &p.alias_name,
            &p.name_folded,
            &p.alias_folded,
            &p.chosung,
        );
    }

    let minimalist = catalog
        .presets
        .iter()
        .find(|p| p.preset_id == 262_195)
        .expect("Minimalist preset 262195");
    assert_eq!(&minimalist.interior_items[0..3], &[44_870, 44_871, 44_872]);
    assert_eq!(
        &minimalist.interior_fixtures[0..3],
        &[66_111, 65_591, 65_848]
    );
    let sample_preset = &catalog.presets[0];
    assert!(
        catalog
            .default_preset(sample_preset.place_name_id, sample_preset.housing_size)
            .is_some()
    );
    for district in [
        crate::housing_scene::ids::HousingDistrict::Mist,
        crate::housing_scene::ids::HousingDistrict::LavenderBeds,
        crate::housing_scene::ids::HousingDistrict::Goblet,
        crate::housing_scene::ids::HousingDistrict::Shirogane,
        crate::housing_scene::ids::HousingDistrict::Empyreum,
    ] {
        for size in [
            crate::housing_scene::ids::HouseSize::Small,
            crate::housing_scene::ids::HouseSize::Medium,
            crate::housing_scene::ids::HouseSize::Large,
        ] {
            let ext = catalog.default_exterior_for(district, size);
            assert!(
                ext.roof_id > 0 && ext.walls_id > 0 && ext.windows_id > 0 && ext.door_id > 0,
                "default_exterior_for({district:?}, {size:?}) missing default parts: {ext:?}"
            );
            assert!(
                catalog.active_united_exterior(&ext, size).is_none(),
                "default_exterior_for({district:?}, {size:?}) must not resolve to united exterior"
            );
        }
    }
}

#[test]
fn sqpack_758_catalog_counts_and_lookups() {
    let dir = game_dir();
    assert!(dir.exists(), "Required fixture missing: {}", dir.display());

    let assets = GameAssets::open(dir).expect("open GameAssets");
    let fast = assets.fast_sqpack();
    let mut pool = fast.new_reader_pool();

    let available = detect_available_languages(&fast, &mut pool);
    assert!(!available.is_empty());
    let default_lang = select_default_language(&available);
    if available.contains(&ExhLang::Ko) {
        assert_eq!(default_lang, ExhLang::Ko);
    } else if available.contains(&ExhLang::En) {
        assert_eq!(default_lang, ExhLang::En);
        for lang in [ExhLang::Ja, ExhLang::En, ExhLang::De, ExhLang::Fr] {
            assert!(
                available.contains(&lang),
                "missing {lang:?} in {available:?}"
            );
        }
        assert_eq!(
            select_alias_language(default_lang, &available),
            Some(ExhLang::Ja)
        );
    }

    let catalog = HousingCatalog::build_from_sqpack(&fast, None).expect("build HousingCatalog");
    assert_eq!(catalog.active_lang, default_lang);
    assert!(!catalog.language_code().is_empty());
    assert!(!catalog.language_label().is_empty());
    assert_eq!(catalog.available_langs, available);

    assert_furniture_and_yard(&catalog, &fast);
    assert_fixtures_and_stains(&catalog);
    assert_aquarium_vase_renovation_and_presets(&catalog);

    let hits = catalog.search(&CatalogQuery {
        text: "686".to_owned(),
        domain: Some(ZoneScope::Interior),
        ..CatalogQuery::default()
    });
    assert_eq!(catalog.furniture[hits[0]].catalog_id, 686);
}

#[test]
fn sqpack_758_icon_decode_and_background_loader_language_switch() {
    let dir = game_dir();
    assert!(dir.exists(), "Required fixture missing: {}", dir.display());

    let assets = GameAssets::open(dir).expect("open GameAssets");
    let fast = assets.fast_sqpack();

    let mut loader = CatalogLoader::spawn(Arc::clone(&fast), None);
    let cat = poll_loader_ready(&mut loader, None);
    assert_eq!(
        cat.furniture
            .iter()
            .filter(|e| e.domain == ZoneScope::Interior)
            .count(),
        1_733
    );

    let mut pool = fast.new_reader_pool();
    let mut saw_transparent_corner = false;
    for entry in cat.furniture.iter().take(16) {
        let icon = decode_icon_rgba8(&fast, &mut pool, entry.icon_id)
            .unwrap_or_else(|| panic!("failed to decode icon {}", entry.icon_id));
        assert_eq!((icon.width, icon.height), (80, 80));
        assert_eq!(icon.premul_rgba.len(), 80 * 80 * 4);
        for px in icon.premul_rgba.chunks_exact(4) {
            let [r, g, b, a] = [px[0], px[1], px[2], px[3]];
            assert!(
                r <= a && g <= a && b <= a,
                "non-premultiplied pixel [{r},{g},{b},{a}] in icon {}",
                entry.icon_id
            );
            if a == 0 {
                saw_transparent_corner = true;
            }
        }
    }
    assert!(saw_transparent_corner, "expected transparent BC1 corners");

    {
        let reno = cat
            .renovations
            .first()
            .expect("retail renovation banner row");
        let banner = decode_icon_rgba8(&fast, &mut pool, reno.icon_id)
            .expect("decode HousingRenovation banner");
        assert_eq!((banner.width, banner.height), (752, 336));
        let thumb = downscale_box_premul(&banner, 80, 80);
        assert_eq!((thumb.width, thumb.height), (80, 80));
        assert_eq!(thumb.premul_rgba.len(), 80 * 80 * 4);
    }

    let &alt_lang = cat
        .available_langs
        .iter()
        .find(|&&lang| lang != cat.active_lang)
        .expect("alternate language for catalog reload");
    loader.reload(Arc::clone(&fast), Some(alt_lang));
    let switched = poll_loader_ready(&mut loader, Some(alt_lang));
    assert_eq!(switched.active_lang, alt_lang);
    assert_eq!(switched.furniture.len(), cat.furniture.len());
}

#[test]
fn sqpack_758_sub_tag_audit_has_no_cross_language_false_positives() {
    let dir = game_dir();
    assert!(dir.exists(), "Required fixture missing: {}", dir.display());

    let assets = GameAssets::open(dir).expect("open GameAssets");
    let fast = assets.fast_sqpack();
    let mut pool = fast.new_reader_pool();
    let available = detect_available_languages(&fast, &mut pool);

    for &lang in &available {
        let catalog = HousingCatalog::build_from_sqpack(&fast, Some(lang))
            .unwrap_or_else(|err| panic!("build catalog for {lang:?}: {err}"));

        let moonlit = catalog
            .furniture_by_catalog(ZoneScope::Interior, 1383)
            .expect("Imitation Moonlit Window (cat 1383)");
        assert_eq!(
            moonlit.sub_tags,
            FurnitureSubTags::FAUX_WINDOW,
            "Imitation Moonlit Window ({lang:?}) must be FAUX_WINDOW only, got {:#x}",
            moonlit.sub_tags
        );

        let candlelit = catalog
            .furniture_by_catalog(ZoneScope::Interior, 1185)
            .expect("Candlelit Sundries (cat 1185)");
        assert_eq!(
            candlelit.sub_tags,
            FurnitureSubTags::LIGHTING,
            "Candlelit Sundries ({lang:?}) must be LIGHTING only, got {:#x}",
            candlelit.sub_tags
        );

        let lighting_and_seating: Vec<_> = catalog
            .furniture
            .iter()
            .filter(|e| {
                (e.sub_tags & (FurnitureSubTags::LIGHTING | FurnitureSubTags::SEATING))
                    == (FurnitureSubTags::LIGHTING | FurnitureSubTags::SEATING)
            })
            .map(|e| (e.catalog_id, e.name.as_str()))
            .collect();
        assert!(
            lighting_and_seating.is_empty(),
            "unexpected LIGHTING & SEATING items for {lang:?}: {lighting_and_seating:?}"
        );
    }

    let default_cat =
        HousingCatalog::build_from_sqpack(&fast, None).expect("build default HousingCatalog");
    let expected_exact = [
        (ZoneScope::Interior, 407, FurnitureSubTags::SEATING), // Broken Heart Chair (Right)
        (ZoneScope::Interior, 515, FurnitureSubTags::SEATING), // Authentic Broken Heart Chair (Right)
        (ZoneScope::Interior, 1036, FurnitureSubTags::FAUX_WINDOW), // Slanted Skylight
        (ZoneScope::Interior, 1194, FurnitureSubTags::FAUX_WINDOW), // Imitation Wooden Skylight
        (ZoneScope::Interior, 1743, FurnitureSubTags::SEATING), // Everkeep Platform Bed
        (ZoneScope::Interior, 16, FurnitureSubTags::NONE),     // Terracotta Pot
        (ZoneScope::Interior, 23, FurnitureSubTags::NONE),     // Woodworking Bench
        (ZoneScope::Interior, 239, FurnitureSubTags::NONE),    // Manor Marching Horn
        (ZoneScope::Interior, 293, FurnitureSubTags::NONE),    // Starlight Dodo
        (ZoneScope::Interior, 470, FurnitureSubTags::NONE),    // Combed Wool Rug
        (ZoneScope::Interior, 490, FurnitureSubTags::NONE), // Little Ladies' Day MMXVI Advertisement
        (ZoneScope::Interior, 797, FurnitureSubTags::NONE), // Adventuring Pack
        (ZoneScope::Interior, 818, FurnitureSubTags::NONE), // Archon Egg Pile
        (ZoneScope::Interior, 825, FurnitureSubTags::NONE), // Fat Cat Bank
        (ZoneScope::Interior, 992, FurnitureSubTags::NONE), // First Chair's Trumpet
        (ZoneScope::Interior, 1039, FurnitureSubTags::NONE), // Trophy of Light
        (ZoneScope::Interior, 1509, FurnitureSubTags::NONE), // Lavender Beds Phasmascape
        (ZoneScope::Exterior, 22, FurnitureSubTags::NONE),  // Miniature Aetheryte
        (ZoneScope::Exterior, 328, FurnitureSubTags::NONE), // Wildflower Bed
        (ZoneScope::Exterior, 359, FurnitureSubTags::NONE), // Hedge-trimmed Flower Bed
    ];
    for (scope, cat_id, expected) in expected_exact {
        let entry = default_cat
            .furniture_by_catalog(scope, cat_id)
            .unwrap_or_else(|| panic!("missing catalog item {scope:?}:{cat_id}"));
        assert_eq!(
            entry.sub_tags, expected,
            "wrong sub-tags for {scope:?}:{cat_id} ({:?}): got {:#x}, expected {expected:#x}",
            entry.name, entry.sub_tags
        );
    }

    let count_tag = |bit: u16| {
        default_cat
            .furniture
            .iter()
            .filter(|e| (e.sub_tags & bit) != 0)
            .count()
    };
    assert!(count_tag(FurnitureSubTags::LOFT) >= 10);
    assert!(count_tag(FurnitureSubTags::PARTITION) >= 100);
    assert!(count_tag(FurnitureSubTags::LIGHTING) >= 130);
    assert!(count_tag(FurnitureSubTags::FAUX_WINDOW) >= 25);
    assert!(count_tag(FurnitureSubTags::STAGE) >= 15);
    assert!(count_tag(FurnitureSubTags::SEATING) >= 150);
}

#[test]
fn sqpack_758_role_taxonomy_sgb_lights_patch_sort_and_lang_parity() {
    let dir = game_dir();
    assert!(dir.exists(), "Required fixture missing: {}", dir.display());

    let assets = GameAssets::open(dir).expect("open GameAssets");
    let fast = assets.fast_sqpack();

    let t0 = Instant::now();
    let en_cat = HousingCatalog::build_from_sqpack(&fast, Some(ExhLang::En))
        .expect("build EN HousingCatalog");
    let build_ms = t0.elapsed().as_millis();
    let ja_cat = HousingCatalog::build_from_sqpack(&fast, Some(ExhLang::Ja))
        .expect("build JA HousingCatalog");

    let indoor: Vec<_> = en_cat
        .furniture
        .iter()
        .filter(|e| e.domain == ZoneScope::Interior)
        .collect();
    assert_eq!(indoor.len(), 1_733);
    assert!(
        en_cat.furniture.iter().all(|e| e.role_mask != 0),
        "every catalog item must have non-zero role_mask"
    );

    // Every one of the 9 indoor CatalogRole categories must have clean non-empty indoor coverage
    for role in CatalogRole::INDOOR {
        let count = indoor
            .iter()
            .filter(|e| (e.role_mask & role.bit()) != 0)
            .count();
        assert!(
            count >= 30,
            "role {role:?} unexpectedly sparse ({count} indoor items)"
        );
    }
    assert!(
        indoor
            .iter()
            .all(|e| (e.role_mask & CatalogRole::OUTDOOR_MASK) == 0),
        "indoor item leaked outdoor role bits"
    );
    assert_sqpack_758_outdoor_taxonomy(&en_cat);

    // SGB Light, LightShaft, and VFX scanner checks on live 7.58 imitation windows
    let sgb_light_cnt = indoor.iter().filter(|e| e.has_sgb_light).count();
    let shaft_cnt = indoor.iter().filter(|e| e.has_lightshaft).count();
    let vfx_cnt = indoor.iter().filter(|e| e.has_vfx).count();
    assert!(
        sgb_light_cnt >= 140,
        "expected >=140 indoor SGB lights, got {sgb_light_cnt}"
    );
    assert!(
        shaft_cnt >= 10,
        "expected >=10 indoor lightshafts, got {shaft_cnt}"
    );
    assert!(
        vfx_cnt >= 20,
        "expected >=20 indoor VFX items, got {vfx_cnt}"
    );

    for (cid, require_shaft, label) in [
        (1383u16, false, "Imitation Moonlit Window"),
        (561u16, true, "Imitation Square / Oblong Window"),
        (1194u16, true, "Imitation Wooden Skylight"),
    ] {
        let entry = en_cat
            .furniture_by_catalog(ZoneScope::Interior, cid)
            .unwrap_or_else(|| panic!("missing {label} (cat {cid})"));
        assert!(
            entry.has_lighting_asset(),
            "{label} ({cid}) must detect real SGB light/lightshaft"
        );
        if require_shaft {
            assert!(
                entry.has_lightshaft,
                "{label} ({cid}) must detect com_lightshaft"
            );
        }
        assert_ne!(entry.role_mask & CatalogRole::WindowsDrapes.bit(), 0);
        assert_ne!(entry.role_mask & CatalogRole::Lighting.bit(), 0);
        assert_eq!(entry.role_mask & CatalogRole::SeatingBeds.bit(), 0);
    }

    let oliphant = en_cat
        .furniture_by_catalog(ZoneScope::Interior, 284)
        .expect("Potted Oliphant's Ear (cat 284)");
    assert_ne!(oliphant.role_mask & CatalogRole::NatureGreenery.bit(), 0);

    // PatchNewest puts newest catalog_id first (strictly descending across indoor items)
    let newest_ids: Vec<u16> = en_cat
        .search(&CatalogQuery {
            domain: Some(ZoneScope::Interior),
            sort: CatalogSort::PatchNewest,
            ..CatalogQuery::default()
        })
        .into_iter()
        .map(|idx| en_cat.furniture[idx].catalog_id)
        .collect();
    assert_eq!(newest_ids.len(), 1_733);
    assert!(newest_ids.windows(2).all(|w| w[0] > w[1]));

    let oldest_ids: Vec<u16> = en_cat
        .search(&CatalogQuery {
            domain: Some(ZoneScope::Interior),
            sort: CatalogSort::PatchOldest,
            ..CatalogQuery::default()
        })
        .into_iter()
        .map(|idx| en_cat.furniture[idx].catalog_id)
        .collect();
    assert_eq!(oldest_ids.len(), 1_733);
    assert!(oldest_ids.windows(2).all(|w| w[0] < w[1]));

    // 100% role_mask & SGB flag parity between EN and JA builds
    assert_eq!(en_cat.furniture.len(), ja_cat.furniture.len());
    for en_item in &en_cat.furniture {
        let ja_item = ja_cat
            .furniture_by_catalog(en_item.domain, en_item.catalog_id)
            .unwrap_or_else(|| {
                panic!(
                    "missing {:?}:{} in JA catalog",
                    en_item.domain, en_item.catalog_id
                )
            });
        assert_eq!(
            en_item.role_mask, ja_item.role_mask,
            "role_mask mismatch EN vs JA for {:?}:{} ({:?} / {:?})",
            en_item.domain, en_item.catalog_id, en_item.name, ja_item.name
        );
        assert_eq!(en_item.has_sgb_light, ja_item.has_sgb_light);
        assert_eq!(en_item.has_lightshaft, ja_item.has_lightshaft);
        assert_eq!(en_item.has_vfx, ja_item.has_vfx);
    }

    let sgb_targets: Vec<(ZoneScope, u16)> = indoor
        .iter()
        .map(|e| (ZoneScope::Interior, e.model_key))
        .collect();
    let t_scan = Instant::now();
    let scanned = crate::catalog::sgb_scan::scan_furniture_sgbs_parallel(&fast, &sgb_targets);
    let scan_ms = t_scan.elapsed().as_millis();
    assert!(
        scanned.len() >= 1_500 && scanned.len() <= sgb_targets.len(),
        "unexpected unique indoor model_key count: {}",
        scanned.len()
    );

    let role_summary: Vec<String> = CatalogRole::INDOOR
        .iter()
        .map(|&role| {
            let cnt = indoor
                .iter()
                .filter(|e| (e.role_mask & role.bit()) != 0)
                .count();
            format!("{role:?}={cnt}")
        })
        .collect();
    eprintln!(
        "[sqpack_758_taxonomy] build={build_ms}ms sgb_scan_indoor={scan_ms}ms indoor={} sgb_light={sgb_light_cnt} lightshaft={shaft_cnt} roles=[{}]",
        indoor.len(),
        role_summary.join(", ")
    );
}

fn assert_sqpack_758_outdoor_taxonomy(cat: &HousingCatalog) {
    let outdoor: Vec<_> = cat
        .furniture
        .iter()
        .filter(|e| e.domain == ZoneScope::Exterior)
        .collect();
    assert_eq!(outdoor.len(), 379);
    for entry in &outdoor {
        assert_eq!(
            entry.role_mask & CatalogRole::INDOOR_MASK,
            0,
            "outdoor {:?} ({}) leaked indoor bits",
            entry.name,
            entry.catalog_id
        );
        assert_ne!(
            entry.role_mask & CatalogRole::OUTDOOR_MASK,
            0,
            "outdoor {:?} ({}) has no outdoor role",
            entry.name,
            entry.catalog_id
        );
    }
    for role in CatalogRole::OUTDOOR {
        let count = outdoor
            .iter()
            .filter(|e| (e.role_mask & role.bit()) != 0)
            .count();
        assert!(
            count >= 20,
            "outdoor role {role:?} unexpectedly sparse ({count} items)"
        );
    }
    for (cid, expected, label) in [
        (341u16, CatalogRole::YardStructure, "Stargazing Deck"),
        (22u16, CatalogRole::YardUtility, "Miniature Aetheryte"),
        (4u16, CatalogRole::YardUtility, "Moogle Letter Box"),
        (180u16, CatalogRole::YardWaterStone, "Hingan Hot Spring"),
        (87u16, CatalogRole::YardFlora, "Eastern Cherry Tree"),
        (18u16, CatalogRole::YardLighting, "Riviera Lamppost"),
        (168u16, CatalogRole::YardDecor, "Moai Statue"),
    ] {
        let entry = cat
            .furniture_by_catalog(ZoneScope::Exterior, cid)
            .unwrap_or_else(|| panic!("missing outdoor {label} ({cid})"));
        assert_ne!(
            entry.role_mask & expected.bit(),
            0,
            "outdoor {label} ({cid}) missing expected role {expected:?}"
        );
    }
}

#[test]
fn sqpack_758_all_languages_ui_font_glyph_coverage() {
    let dir = game_dir();
    assert!(dir.exists(), "Required fixture missing: {}", dir.display());

    let assets = GameAssets::open(dir).expect("open GameAssets");
    let fast = assets.fast_sqpack();
    let mut pool = fast.new_reader_pool();
    let available = detect_available_languages(&fast, &mut pool);

    let ctx = egui::Context::default();
    ctx.set_fonts(crate::ui::build_ui_font_definitions());
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::new(400.0, 200.0));

    let mut missing: Vec<(ExhLang, char, u32, String)> = Vec::new();
    let mut total_unique_chars = 0usize;
    let mut checked_names = 0usize;

    let _ = ctx.run(
        egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        },
        |egui_ctx| {
            egui_ctx.fonts(|fonts| {
                let font_id = egui::FontId::proportional(14.0);
                for &lang in &available {
                    let catalog = HousingCatalog::build_from_sqpack(&fast, Some(lang))
                        .unwrap_or_else(|err| panic!("build catalog for {lang:?}: {err}"));
                    let mut seen = std::collections::BTreeSet::new();
                    let names = catalog
                        .furniture
                        .iter()
                        .map(|e| e.name.as_str())
                        .chain(catalog.fixtures.iter().map(|e| e.name.as_str()))
                        .chain(catalog.stains.iter().map(|e| e.name.as_str()))
                        .chain(catalog.aquarium_fish.iter().map(|e| e.name.as_str()))
                        .chain(catalog.aquarium_trims.iter().map(|e| e.name.as_str()))
                        .chain(catalog.material_choices.iter().map(|e| e.name.as_str()))
                        .chain(catalog.renovations.iter().map(|e| e.name.as_str()));
                    for name in names {
                        checked_names += 1;
                        for ch in name
                            .chars()
                            .filter(|c| !c.is_whitespace() && !c.is_control())
                        {
                            if seen.insert(ch) && !fonts.has_glyph(&font_id, ch) {
                                missing.push((lang, ch, u32::from(ch), name.to_owned()));
                            }
                        }
                    }
                    total_unique_chars += seen.len();
                }
            });
        },
    );

    eprintln!(
        "[sqpack_758_font_coverage] langs={available:?} checked_names={checked_names} unique_lang_chars={total_unique_chars} missing={}",
        missing.len()
    );
    assert!(
        missing.is_empty(),
        "missing UI font glyphs in 7.58 catalog names ({} missing): {:?}",
        missing.len(),
        &missing[..missing.len().min(20)]
    );
}
