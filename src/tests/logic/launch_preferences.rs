use crate::assets::env::{WeatherCatalog, WeatherOption};
use crate::editor::document::AtmosphereSettings;
use crate::editor::document::{PlacedObject, PresetDocument};
use crate::launch::PreviewOverrides;
use crate::renderer::RenderOptions;
use crate::scene::ids::{ObjectId, ZoneScope};
use crate::settings::AppSettings;

fn args(flags: &[&str]) -> crate::cli::CliArgs {
    crate::cli::parse_args(flags.iter().map(|s| s.to_string())).unwrap()
}

#[test]
fn stage2_atmosphere_slider_merge_stays_within_the_authored_field() {
    use crate::editor::EditorSession;
    let mut session = EditorSession::new(PresetDocument::default());
    let initial = session.document.atmosphere;
    let mut light = initial;
    light.light_level = 2;
    session.set_atmosphere(light, true, 100).unwrap();
    light.light_level = 4;
    session.set_atmosphere(light, true, 110).unwrap();
    let at_night = AtmosphereSettings {
        eorzea_hour: 23.5,
        ..light
    };
    session.set_atmosphere(at_night, true, 115).unwrap();
    session.undo().unwrap();
    assert_eq!(session.document.atmosphere, light);
    session.undo().unwrap();
    assert_eq!(session.document.atmosphere, initial);
    assert!(!session.is_dirty());
}

#[test]
fn preview_overrides_preserve_authored_document() {
    let mut doc = PresetDocument::default();
    doc.interior.furniture.push(PlacedObject {
        id: ObjectId::new(3).unwrap(),
        sgb_state: 2,
        ..Default::default()
    });
    doc.exterior
        .get_or_insert_with(Default::default)
        .furniture
        .push(PlacedObject {
            id: ObjectId::new(5).unwrap(),
            sgb_state: 2,
            ..Default::default()
        });
    let original = doc.clone();
    let args = args(&[
        "--empty-room",
        "--territory",
        "342",
        "--window-style",
        "5",
        "--door-stain",
        "7",
        "--light-level",
        "3",
        "--weather",
        "7",
        "--sgb-state",
        "0",
    ]);
    let preview = PreviewOverrides::from_cli(&args, true);
    let visible = preview.scene_input(&doc, true);
    assert_eq!(
        doc, original,
        "CLI is a projection of the authored document"
    );
    assert_eq!(
        visible.objects.len(),
        1,
        "interactive must retain editable owners"
    );
    assert_eq!(
        visible.objects[0].sgb_state, 0,
        "explicit zero overrides authored state"
    );
    assert_eq!(visible.territory_id, 342);
    doc.shell.active_scope = ZoneScope::Exterior;
    let still_authored = doc.clone();
    let empty = preview.scene_input(&doc, !args.empty_room);
    assert!(
        empty.objects.is_empty(),
        "external empty room skips yard object preparation"
    );
    assert_eq!(doc, still_authored);
}

#[test]
fn ui_edit_does_not_persist_unrelated_launch_options() {
    let mut prefs = AppSettings::default();
    let before = RenderOptions {
        show_furniture: false,
        enable_vfx: false,
        enable_bloom: false,
        max_fps: 144,
        ..Default::default()
    };
    let mut after = before;
    let ctx = egui::Context::default();
    let mut current = egui::Rect::NOTHING;
    let mut frame = |events| {
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(400., 300.),
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    current = ui.checkbox(&mut after.enable_taa, "Temporal AA").rect;
                });
            },
        );
        current.center()
    };
    let pos = frame(vec![]);
    frame(vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Default::default(),
        },
    ]);
    frame(vec![egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: Default::default(),
    }]);
    assert!(!after.enable_taa);
    crate::launch::record_graphics_edit(&mut prefs, before, after);
    assert!(!prefs.graphics.enable_taa);
    assert!(
        prefs.graphics.show_furniture && prefs.graphics.enable_vfx && prefs.graphics.enable_bloom
    );
    assert_ne!(prefs.display.max_fps, 144);
}

#[test]
fn authored_weather_and_time_use_the_same_rules_on_open_and_rebuild() {
    let base = AtmosphereSettings {
        eorzea_hour: 4.0,
        weather_id: Some(7),
        ..Default::default()
    };
    let catalog = WeatherCatalog {
        zone_weathers: [2, 7]
            .map(|id| WeatherOption {
                id,
                name: id.to_string(),
            })
            .to_vec(),
        ..Default::default()
    };
    let mut options = RenderOptions::default();
    let omitted = PreviewOverrides::from_cli(&args(&[]), true);
    omitted.apply_atmosphere(base, &catalog, 2, &mut options);
    assert_eq!((options.eorzea_hour, options.weather_id), (4.0, 7));
    let explicit =
        PreviewOverrides::from_cli(&args(&["--eorzea-time", "12", "--weather", "8"]), true);
    explicit.apply_atmosphere(base, &catalog, 2, &mut options);
    assert_eq!((options.eorzea_hour, options.weather_id), (12.0, 2));
    omitted.apply_atmosphere(
        AtmosphereSettings {
            weather_id: None,
            ..base
        },
        &catalog,
        2,
        &mut options,
    );
    assert_eq!(options.weather_id, 2);
    assert_eq!(base.weather_id, Some(7));
}

#[test]
fn warm_edits_and_cold_projection_agree_on_explicit_zero_and_fixtures() {
    use crate::editor::delta::{ObjectBuildSpec, SceneDelta};
    use crate::scene::ids::{FixtureSlot, HouseSize};
    let mut doc = PresetDocument::default();
    doc.interior.furniture.push(PlacedObject {
        id: ObjectId::new(4).unwrap(),
        sgb_state: 2,
        ..Default::default()
    });
    let ordinary = PreviewOverrides::from_cli(&args(&[]), true);
    assert_eq!(ordinary.scene_input(&doc, true).objects[0].sgb_state, 2);
    let preview = PreviewOverrides::from_cli(
        &args(&[
            "--sgb-state",
            "0",
            "--window-style",
            "8",
            "--window-stain",
            "13",
        ]),
        true,
    );
    let input = preview.scene_input(&doc, true);
    let source = doc.interior.furniture.first().unwrap();
    let spec = ObjectBuildSpec::from_placed(ZoneScope::Interior, source);
    let deltas = [
        SceneDelta::ReplaceObject(Box::new(spec)),
        SceneDelta::SetFixtureStyle {
            slot: FixtureSlot::InteriorWindow,
            fixture_id: 1,
            stain: 0,
        },
    ];
    let effective = preview.live_deltas(&deltas, false, &WeatherCatalog::default(), 2);
    assert!(
        matches!(&effective[0],SceneDelta::ReplaceObject(s) if s.sgb_state==input.objects[0].sgb_state && s.sgb_state==0)
    );
    assert!(matches!(
        &effective[1],
        SceneDelta::SetFixtureStyle {
            fixture_id: 8,
            stain: 13,
            ..
        }
    ));
    assert_eq!(input.interior.window_style, 8);
    assert_eq!(input.interior.window_stain, 13);
    doc.shell.size = HouseSize::Apartment;
    assert_eq!(
        preview.scene_input(&doc, true).interior.window_style,
        doc.interior.fixtures.window_style
    );
}

#[test]
fn settings_debounce_and_close_skip_clean_values_and_retry_failed_edits() {
    use crate::window::settings_writer::SettingsWriter;
    use std::time::{Duration, Instant};
    let mut prefs = AppSettings::default();
    let mut writer = SettingsWriter::new(&prefs, false);
    let start = Instant::now();
    writer
        .flush(&prefs, start, false, true, |_| {
            panic!("clean close should not write preferences")
        })
        .unwrap();
    prefs.graphics.enable_bloom = !prefs.graphics.enable_bloom;
    writer
        .flush(&prefs, start, false, false, |_| panic!("debounce pending"))
        .unwrap();
    let due = start + Duration::from_millis(300);
    assert!(
        writer
            .flush(&prefs, due, false, false, |_| anyhow::bail!(
                "test write failure"
            ))
            .is_err()
    );
    writer
        .flush(&prefs, due, false, false, |_| panic!("retry throttled"))
        .unwrap();
    let mut saved = None;
    writer
        .flush(&prefs, due, false, true, |s| {
            saved = Some(s.clone());
            Ok(())
        })
        .unwrap();
    assert_eq!(saved.as_ref(), Some(&prefs));
    writer
        .flush(&prefs, due, true, true, |_| panic!("already saved"))
        .unwrap();
}
