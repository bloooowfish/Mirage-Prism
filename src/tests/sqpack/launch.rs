use anyhow::Result;

use crate::assets::GameAssets;
use crate::cli::parse_args;
use crate::editor::document::{PlacedObject, PresetDocument, PresetId};
use crate::editor::repo::PresetRepository;
use crate::housing_scene::ids::{HouseSize, HousingDistrict, ObjectId, SceneOwner};
use crate::settings::{AppSettings, load_or_migrate_settings, save_settings};
use crate::tests::fixtures::game_dir;

#[test]
fn preset_launch_entry_points_preserve_disk_and_share_effective_atmosphere() -> Result<()> {
    let temp = super::mansion_live_edit_stress::TempDir::new("launch-overrides");
    let root = temp.path();
    let repo = PresetRepository::open(root.to_owned())?;
    let mut source = PresetDocument::new_blank(
        PresetId::new("cli-sources")?,
        "CLI sources".to_owned(),
        HouseSize::Small,
        HousingDistrict::Mist,
        123,
    );
    source.atmosphere.eorzea_hour = 3.5;
    source.atmosphere.weather_id = None;
    let owner = ObjectId::new(4).unwrap();
    source.interior.furniture.push(PlacedObject {
        id: owner,
        catalog_id: 766,
        sgb_state: 2,
        ..Default::default()
    });
    source.validate_and_sanitize()?;
    let path = root.join("launch.mprism.json");
    let bytes = serde_json::to_vec_pretty(&source)?;
    std::fs::write(&path, &bytes)?;
    let prefs = AppSettings::default();
    save_settings(root, &prefs)?;
    let settings_file = crate::settings::resolve_settings_path(root);
    let prefs_bytes = std::fs::read(&settings_file)?;
    let mut assets = GameAssets::open(game_dir())?;
    let base = [
        "--preset",
        path.to_str().unwrap(),
        "--presets-dir",
        root.to_str().unwrap(),
        "--db",
        "none",
    ];
    let args = parse_args(
        base.into_iter()
            .chain([
                "--empty-room",
                "--weather",
                "65535",
                "--sgb-state",
                "0",
                "--eorzea-time",
                "12",
                "--no-vfx",
                "--no-shadows",
                "--no-bloom",
                "--max-fps",
                "144",
                "--fov",
                "105",
            ])
            .map(str::to_owned),
    )?;
    let doc = crate::load_initial_interactive_preset(&args, &repo, None, &assets, None)?;
    assert_eq!(doc, source);
    assert!((crate::interactive_camera(&args, &prefs.camera).hfov_deg() - 105.0).abs() < 0.001);
    let crate::InteractiveScene {
        scene: interactive,
        options,
        ..
    } = crate::prepare_interactive_scene(&args, &mut assets, &prefs, &doc)?;
    assert!(
        interactive
            .owner_worlds
            .contains_key(&SceneOwner::Placed(owner).to_owner_tag())
    );
    assert!(
        !options.scene.show_furniture
            && !options.scene.enable_vfx
            && !options.shadow.enabled
            && !options.postfx.enable_bloom
    );
    assert_eq!(
        options.atmosphere.weather_id,
        interactive.env.active.weather_id
    );
    assert_eq!(options.atmosphere.eorzea_hour, 12.0);
    assert_eq!(options.scene.max_fps, 144);
    let (empty, headless) = crate::headless::prepare_headless_scene(&args, &mut assets)?;
    assert!(
        !empty
            .owner_worlds
            .contains_key(&SceneOwner::Placed(owner).to_owner_tag())
    );
    assert!(!empty.draw_items.is_empty());
    assert_eq!(
        (
            headless.atmosphere.weather_id,
            headless.atmosphere.eorzea_hour
        ),
        (
            options.atmosphere.weather_id,
            options.atmosphere.eorzea_hour
        )
    );
    let unmodified = parse_args(base.into_iter().map(str::to_owned))?;
    assert!(crate::interactive_camera(&unmodified, &prefs.camera).is_retail_default_fov());
    let (normal, normal_opts) = crate::headless::prepare_headless_scene(&unmodified, &mut assets)?;
    assert!(
        normal
            .owner_worlds
            .contains_key(&SceneOwner::Placed(owner).to_owner_tag())
    );
    assert_eq!(normal_opts.atmosphere.eorzea_hour, 3.5);
    assert!(
        normal_opts.scene.show_furniture
            && normal_opts.scene.enable_vfx
            && normal_opts.shadow.enabled
            && normal_opts.postfx.enable_bloom
    );
    assert_eq!(std::fs::read(path)?, bytes);
    assert_eq!(std::fs::read(settings_file)?, prefs_bytes);
    assert_eq!(load_or_migrate_settings(root).settings, prefs);
    Ok(())
}

#[test]
fn table_preview_and_db_empty_room_keep_separate_scene_builders() -> Result<()> {
    let mut assets = GameAssets::open(game_dir())?;
    let table_args = parse_args(
        [
            "--table-only",
            "--catalog",
            "766",
            "--sgb-state",
            "0",
            "--db",
            "none",
        ]
        .into_iter()
        .map(str::to_owned),
    )?;
    let (table, _) = crate::headless::prepare_headless_scene(&table_args, &mut assets)?;
    assert!(table.draw_items.iter().any(|draw| matches!(
        SceneOwner::from_owner_tag(draw.owner),
        Some(SceneOwner::Placed(_))
    )));
    let db = crate::tests::fixtures::db_path();
    assert!(db.is_file(), "expected DB fixture {}", db.display());
    let db_args = parse_args(
        [
            "--db",
            db.to_str().unwrap(),
            "--estate",
            "34000003",
            "--empty-room",
        ]
        .into_iter()
        .map(str::to_owned),
    )?;
    let (empty, options) = crate::headless::prepare_headless_scene(&db_args, &mut assets)?;
    assert!(!options.scene.show_furniture);
    assert!(!empty.draw_items.is_empty());
    assert!(
        empty
            .draw_items
            .iter()
            .all(|draw| draw.owner_furniture_id.is_none())
    );
    assert!(empty.summary.contains("furn=0 items"));
    Ok(())
}
