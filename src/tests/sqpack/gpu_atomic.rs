use anyhow::Result;
use glam::{Mat4, Vec3};

use crate::assets::GameAssets;
use crate::editor::delta::{ObjectBuildSpec, SceneDelta};
use crate::editor::document::{PlacedObject, PresetDocument, Transform3D};
use crate::editor::picking::PickRay;
use crate::editor::scene_adapter::SceneInput;
use crate::housing_assets::HousingAssetTables;
use crate::housing_live::HousingLiveRuntime;
use crate::housing_scene::ids::{FixtureSlot, HouseSize, SceneOwner, ZoneScope};
use crate::renderer::dynamic_scene::test_failures::{FailurePoint, fail_next};
use crate::renderer::{AtmosphereOptions, RenderOptions, Renderer, camera::Camera};
use crate::tests::fixtures::game_dir;

struct Fixture {
    assets: GameAssets,
    renderer: Renderer,
    live: HousingLiveRuntime,
    input: SceneInput,
    spec: ObjectBuildSpec,
}

#[test]
fn stage3_wall_layout_failure_preserves_existing_instances_keys_and_animation_indices() -> Result<()>
{
    assert!(
        game_dir().is_dir(),
        "Missing SqPack fixture: {}",
        game_dir().display()
    );
    let mut f = Fixture::open()?;
    let slot = FixtureSlot::GroundWalls;
    let source = f
        .renderer
        .dynamic_scene_owner_bg_change_materials(SceneOwner::Fixture(slot).to_owner_tag());
    assert!(!source.is_empty());
    let housing = HousingAssetTables::load(&f.assets)?;
    let id = housing
        .interior_fixtures
        .keys()
        .copied()
        .filter(|&id| {
            housing
                .interior_fixture_mtrl(id, 9)
                .is_some_and(|p| f.assets.exists(&p) && !source.contains(&p))
        })
        .min()
        .expect("alternate wall");
    let change = SceneDelta::SetFixtureStyle {
        slot,
        fixture_id: id,
        stain: 0,
    };
    let before = f.renderer.dynamic_scene_batch_snapshots();
    let animated = f.renderer.dynamic_scene_animated_instances().to_vec();
    assert!(
        !animated.is_empty(),
        "room must contain an animated instance for reverse-index coverage"
    );
    let lights = f.renderer.dynamic_scene_light_alive().to_vec();
    let ray = f.ray();
    fail_next(FailurePoint::BatchLayout);
    assert!(
        f.live
            .apply_scene_deltas(
                &mut f.renderer,
                &mut f.assets,
                std::slice::from_ref(&change),
                None,
            )
            .is_err()
    );
    assert_eq!(f.renderer.dynamic_scene_batch_snapshots(), before);
    assert_eq!(f.renderer.dynamic_scene_animated_instances(), animated);
    assert_eq!(f.renderer.dynamic_scene_light_alive(), lights);
    assert!(f.picked(&ray));
    f.frame()?;
    f.live
        .apply_scene_deltas(&mut f.renderer, &mut f.assets, &[change], None)?;
    assert_ne!(f.renderer.dynamic_scene_batch_snapshots(), before);
    f.frame()
}

impl Fixture {
    fn open() -> Result<Self> {
        let mut assets = GameAssets::open(game_dir())?;
        let housing = HousingAssetTables::load(&assets)?;
        let (&catalog_id, _) = housing
            .furniture
            .iter()
            .filter(|(_, row)| {
                row.employment_npc_list_id().is_none()
                    && row.model_key > 0
                    && assets.exists(&row.sgb_path())
            })
            .min_by_key(|(id, row)| (row.model_key, **id))
            .expect("installed indoor model");
        let mut doc = PresetDocument::default();
        doc.shell.size = HouseSize::Small;
        doc.shell.territory_override = Some(342);
        let id = doc.allocate_object_id();
        doc.interior.furniture.push(PlacedObject {
            id,
            catalog_id,
            ..Default::default()
        });
        let input = SceneInput::from_preset(&doc);
        let scene = crate::housing_scene::build_from_input(&mut assets, &input)?;
        let live = HousingLiveRuntime::new(&assets, &scene)?;
        let renderer = Renderer::new_interactive(None, 256, 144, &mut assets, &scene)?;
        let spec = ObjectBuildSpec {
            id,
            scope: ZoneScope::Interior,
            catalog_id,
            world: Mat4::IDENTITY,
            stain: 0,
            material_item_key: 0,
            object_data: Default::default(),
            sgb_state: 0,
            hidden: false,
            vfx_disabled: false,
        };
        Ok(Self {
            assets,
            renderer,
            live,
            input,
            spec,
        })
    }
    fn ray(&self) -> PickRay {
        let (min, max) = self
            .renderer
            .owner_world_aabb(SceneOwner::Placed(self.spec.id).to_owner_tag())
            .unwrap();
        let center = (min + max) * 0.5;
        let origin = center + Vec3::new(0.0, 3.0, 3.0);
        PickRay {
            origin,
            dir: (center - origin).normalize(),
        }
    }
    fn picked(&mut self, ray: &PickRay) -> bool {
        self.live
            .pick_viewport_ray(&self.renderer, &mut self.assets, ray, true)
            .placed_hits
            .iter()
            .any(|h| h.owner == SceneOwner::Placed(self.spec.id))
    }
    fn frame(&mut self) -> Result<()> {
        self.renderer.render(
            &Camera::default(),
            RenderOptions {
                atmosphere: AtmosphereOptions {
                    is_indoor: true,
                    ..Default::default()
                },
                ..Default::default()
            },
        )?;
        self.renderer.finish_gpu()
    }
}

#[test]
fn stage3_invalid_replacement_preserves_mesh_and_first_delta_and_allows_retry() -> Result<()> {
    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let mut f = Fixture::open()?;
    let owner = SceneOwner::Placed(f.spec.id).to_owner_tag();
    let ray = f.ray();
    assert!(f.picked(&ray));
    let original = f.renderer.owner_world_aabb(owner);
    let hidden = SceneDelta::SetHidden {
        scope: f.spec.scope,
        id: f.spec.id,
        hidden: true,
    };
    let mut broken = f.spec.clone();
    broken.catalog_id = (1..=u16::MAX)
        .rev()
        .find(|id| !f.live.housing_assets_mut().furniture.contains_key(id))
        .unwrap();
    // Unmapped catalog IDs resolve to placeholders by design; register an entry whose SGB
    // does not exist so both `ReplaceObject` and `rebuild_shell` exercise asset load failure.
    let broken_entry = crate::housing_assets::FurnitureCatalogEntry {
        model_key: u16::MAX,
        usage_type: 0,
        usage_parameter: 0,
        item_id: 0,
    };
    assert!(!f.assets.exists(&broken_entry.sgb_path()));
    f.live
        .housing_assets_mut()
        .furniture
        .insert(broken.catalog_id, broken_entry);
    let mut broken_shell = f.input.clone();
    broken_shell.objects[0].catalog_id = broken.catalog_id;
    assert!(
        f.live
            .apply_scene_deltas(
                &mut f.renderer,
                &mut f.assets,
                &[hidden, SceneDelta::ReplaceObject(Box::new(broken))],
                None,
            )
            .is_err()
    );
    assert_eq!(f.renderer.owner_world_aabb(owner), original);
    assert!(
        f.picked(&ray),
        "failed edit removed or hid the original mesh"
    );
    assert!(
        f.live
            .rebuild_shell(&mut f.renderer, &mut f.assets, &broken_shell)
            .is_err()
    );
    assert_eq!(f.renderer.owner_world_aabb(owner), original);
    assert!(f.picked(&ray));
    f.frame()?;
    f.live.apply_scene_deltas(
        &mut f.renderer,
        &mut f.assets,
        &[SceneDelta::ReplaceObject(Box::new(f.spec.clone()))],
        None,
    )?;
    assert!(f.picked(&ray));
    Ok(())
}

#[test]
fn stage3_nth_delta_failure_does_not_publish_transform_or_hidden_pick_state() -> Result<()> {
    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let mut f = Fixture::open()?;
    let ray = f.ray();
    let deltas = [
        SceneDelta::SetTransform {
            scope: f.spec.scope,
            id: f.spec.id,
            transform: Transform3D {
                pos: [8.0, 0.0, 0.0],
                rotation_rad: 0.0,
            },
            teleport: true,
        },
        SceneDelta::SetHidden {
            scope: f.spec.scope,
            id: f.spec.id,
            hidden: true,
        },
    ];
    let owner = SceneOwner::Placed(f.spec.id).to_owner_tag();
    let before = f.renderer.owner_world_aabb(owner);
    fail_next(FailurePoint::Delta(2));
    assert!(
        f.live
            .apply_scene_deltas(&mut f.renderer, &mut f.assets, &deltas, None)
            .is_err()
    );
    assert_eq!(f.renderer.owner_world_aabb(owner), before);
    assert!(f.picked(&ray));
    f.live
        .apply_scene_deltas(&mut f.renderer, &mut f.assets, &deltas, None)?;
    assert!(!f.picked(&ray));
    f.frame()
}

#[test]
fn stage3_failed_shell_rebuild_preserves_reflection_resources() -> Result<()> {
    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let mut f = Fixture::open()?;
    f.renderer
        .set_env_map_path_for_test(Some("test/previous-zone.tex".into()));
    let old = f.renderer.reflection_srv_raw_for_test();
    let ray = f.ray();
    fail_next(FailurePoint::Rebuild);
    assert!(
        f.live
            .rebuild_shell(&mut f.renderer, &mut f.assets, &f.input)
            .is_err()
    );
    assert_eq!(old, f.renderer.reflection_srv_raw_for_test());
    assert!(f.picked(&ray));
    f.frame()?;
    f.live
        .rebuild_shell(&mut f.renderer, &mut f.assets, &f.input)?;
    assert!(f.picked(&ray));
    Ok(())
}

#[test]
fn stage3_missing_second_required_mount_rejects_entire_fixture() -> Result<()> {
    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let mut f = Fixture::open()?;
    let slot = FixtureSlot::InteriorWindow;
    let good = f
        .live
        .fixture_mounts
        .iter()
        .find(|m| m.slot == slot && !m.default_sgb.is_empty())
        .expect("small room window")
        .clone();
    let mut bad = good.clone();
    bad.default_sgb = "test/missing-second-window.sgb".into();
    f.live.fixture_mounts = vec![good.clone(), bad];
    let owner = SceneOwner::Fixture(slot).to_owner_tag();
    let before = f.renderer.owner_instance_count(owner);
    let collision = f.live.shell_collision().triangles.clone();
    assert!(before > 0);
    let change = SceneDelta::SetFixtureStyle {
        slot,
        fixture_id: 0,
        stain: 0,
    };
    assert!(
        f.live
            .apply_scene_deltas(
                &mut f.renderer,
                &mut f.assets,
                std::slice::from_ref(&change),
                None,
            )
            .is_err()
    );
    assert_eq!(f.renderer.owner_instance_count(owner), before);
    assert_eq!(f.live.shell_collision().triangles, collision);
    f.live.fixture_mounts = vec![good];
    f.live
        .apply_scene_deltas(&mut f.renderer, &mut f.assets, &[change], None)?;
    f.live.fixture_mounts[0].default_sgb.clear();
    f.live.apply_scene_deltas(
        &mut f.renderer,
        &mut f.assets,
        &[SceneDelta::SetFixtureStyle {
            slot,
            fixture_id: 0,
            stain: 0,
        }],
        None,
    )?;
    assert_eq!(f.renderer.owner_instance_count(owner), 0);
    f.frame()
}
