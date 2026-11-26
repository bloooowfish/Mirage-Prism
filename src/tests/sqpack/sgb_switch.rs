use crate::assets::GameAssets;
use crate::scene::{Scene, TableCustomOptions, sgb_timeline::evaluate_layout_timelines};
use crate::tests::fixtures::game_dir;

#[test]
fn housing_switches_follow_authored_slots_and_member_controls() {
    let dir = game_dir();
    assert!(dir.exists(), "Required fixture missing: {}", dir.display());
    let mut assets = GameAssets::open(dir).unwrap();
    let mut timeline = |model: u16, state, placed| {
        let path = format!("bgcommon/hou/indoor/general/{model:04}/asset/fun_b0_m{model:04}.sgb");
        evaluate_layout_timelines(&assets.read_bytes(&path).unwrap(), state, placed).initial
    };
    let lantern = timeline(545, 0, true);
    assert_eq!(lantern.light_active.get(&17), Some(&false));
    assert!(lantern.emissive_off.contains(&11));
    assert_eq!(timeline(545, 2, true).light_active.get(&17), Some(&true));
    assert!(timeline(545, 0, false).light_active.is_empty());
    for model in [1263, 1264] {
        assert!(timeline(model, 0, true).vfx_active.values().any(|&v| v));
    }
    // The initial housing switch overlay must preserve the fireplace and pendant defaults.
    for model in [72, 73, 1157, 1304, 1094] {
        let placed = timeline(model, 0, true);
        let authored = timeline(model, 0, false);
        assert_eq!(placed.vfx_active, authored.vfx_active, "model {model}");
        assert_eq!(placed.light_active, authored.light_active, "model {model}");
        assert_eq!(placed.visibility, authored.visibility, "model {model}");
    }
    for catalog in [1153u16, 10] {
        let scene = Scene::build_table_only(
            &mut assets,
            Some(catalog),
            0,
            &TableCustomOptions::default(),
        )
        .unwrap();
        assert!(
            scene.vfx_instances.iter().all(|v| !v.visible),
            "catalog {catalog} initially emitted VFX"
        );
    }
    for model in [72, 73, 1157, 1304, 1094] {
        let catalog = assets
            .furniture
            .iter()
            .find_map(|(&id, entry)| (entry.model_key == model).then_some(id))
            .unwrap_or_else(|| panic!("no housing catalog entry for model {model}"));
        let scene = Scene::build_table_only(
            &mut assets,
            Some(catalog),
            0,
            &TableCustomOptions::default(),
        )
        .unwrap();
        assert!(
            scene.point_lights.iter().any(|light| light.visible)
                || scene.vfx_instances.iter().any(|v| v.visible),
            "catalog {catalog} lost its authored light or fire"
        );
    }
}
