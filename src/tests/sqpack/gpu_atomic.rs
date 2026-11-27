use super::test_failures::{FailurePoint, fail_next};
use crate::assets::GameAssets;
use crate::editor::delta::{ObjectBuildSpec, SceneDelta};
use crate::editor::document::{PlacedObject, PresetDocument, Transform3D};
use crate::editor::picking::PickRay;
use crate::editor::scene_adapter::SceneInput;
use crate::renderer::{RenderOptions, Renderer, camera::Camera};
use crate::scene::{
    Scene,
    ids::{FixtureSlot, HouseSize, SceneOwner, ZoneScope},
};
use crate::tests::fixtures::game_dir;
use anyhow::Result;
use glam::{Mat4, Vec3};
use windows::core::Interface;

struct Fixture {
    assets: GameAssets,
    renderer: Renderer,
    input: SceneInput,
    spec: ObjectBuildSpec,
}

#[derive(Debug, PartialEq)]
struct BatchSnapshot {
    key: Option<super::handles::BatchKey>,
    owners: Vec<(SceneOwner, Mat4, Option<usize>)>,
    bounds: (Vec3, Vec3),
}

fn batches(renderer: &Renderer) -> Vec<BatchSnapshot> {
    let gpu = &renderer.scene_gpu;
    let index = &gpu.live_edit.as_ref().unwrap().index;
    gpu.batches
        .iter()
        .enumerate()
        .map(|(bi, batch)| {
            for (ii, instance) in batch.instances.iter().enumerate() {
                if instance.owner != SceneOwner::Shell {
                    assert!(
                        index.handles[&instance.owner]
                            .instances
                            .iter()
                            .any(|r| r.batch_idx == bi && r.inst_idx == ii)
                    );
                }
                if let Some(slot) = instance.anim_list_slot {
                    assert_eq!(gpu.animated_batch_instances[slot], (bi, ii));
                }
            }
            let key = index.batch_meta[bi].as_ref().map(|meta| meta.key.clone());
            if let Some(key) = &key {
                assert_eq!(index.batch_key_to_idx.get(key), Some(&bi));
            }
            BatchSnapshot {
                key,
                owners: batch
                    .instances
                    .iter()
                    .map(|i| (i.owner, i.world, i.anim_list_slot))
                    .collect(),
                bounds: (batch.batch_aabb_min, batch.batch_aabb_max),
            }
        })
        .collect()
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
    let index = &f.renderer.scene_gpu.live_edit.as_ref().unwrap().index;
    let source: Vec<_> = index.handles[&SceneOwner::Fixture(slot)]
        .instances
        .iter()
        .filter_map(|r| index.batch_meta[r.batch_idx].as_ref())
        .filter(|m| m.is_bg_change_slot)
        .map(|m| m.key.mtrl_path.clone())
        .collect();
    assert!(!source.is_empty());
    let id = f
        .assets
        .interior_fixtures
        .keys()
        .copied()
        .filter(|&id| {
            f.assets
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
    let before = batches(&f.renderer);
    let animated = f.renderer.scene_gpu.animated_batch_instances.clone();
    assert!(
        !animated.is_empty(),
        "room must contain an animated instance for reverse-index coverage"
    );
    let lights = f.renderer.scene_gpu.light_alive.clone();
    let ray = f.ray();
    fail_next(FailurePoint::BatchLayout);
    assert!(
        f.renderer
            .apply_scene_deltas(&mut f.assets, std::slice::from_ref(&change), None)
            .is_err()
    );
    assert_eq!(batches(&f.renderer), before);
    assert_eq!(f.renderer.scene_gpu.animated_batch_instances, animated);
    assert_eq!(f.renderer.scene_gpu.light_alive, lights);
    assert!(f.picked(&ray));
    f.frame()?;
    f.renderer
        .apply_scene_deltas(&mut f.assets, &[change], None)?;
    assert_ne!(batches(&f.renderer), before);
    f.frame()
}

impl Fixture {
    fn open() -> Result<Self> {
        let mut assets = GameAssets::open(game_dir())?;
        let (&catalog_id, _) = assets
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
        let scene = Scene::build_from_input(&mut assets, &input)?;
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
            input,
            spec,
        })
    }
    fn ray(&self) -> PickRay {
        let (min, max) = self
            .renderer
            .owner_world_aabb(SceneOwner::Placed(self.spec.id))
            .unwrap();
        let center = (min + max) * 0.5;
        let origin = center + Vec3::new(0.0, 3.0, 3.0);
        PickRay {
            origin,
            dir: (center - origin).normalize(),
        }
    }
    fn picked(&mut self, ray: &PickRay) -> bool {
        self.renderer
            .pick_viewport_ray(&mut self.assets, ray, true)
            .placed_hits
            .iter()
            .any(|h| h.owner == SceneOwner::Placed(self.spec.id))
    }
    fn frame(&mut self) -> Result<()> {
        self.renderer.render(
            &Camera::default(),
            RenderOptions {
                is_indoor: true,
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
    let owner = SceneOwner::Placed(f.spec.id);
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
        .find(|id| !f.assets.furniture.contains_key(id))
        .unwrap();
    // Unmapped catalog IDs resolve to placeholders by design; register an entry whose SGB
    // does not exist so both `ReplaceObject` and `rebuild_shell` exercise asset load failure.
    let broken_entry = crate::assets::FurnitureCatalogEntry {
        model_key: u16::MAX,
        usage_type: 0,
        usage_parameter: 0,
        item_id: 0,
    };
    assert!(!f.assets.exists(&broken_entry.sgb_path()));
    f.assets.furniture.insert(broken.catalog_id, broken_entry);
    let mut broken_shell = f.input.clone();
    broken_shell.objects[0].catalog_id = broken.catalog_id;
    assert!(
        f.renderer
            .apply_scene_deltas(
                &mut f.assets,
                &[hidden, SceneDelta::ReplaceObject(Box::new(broken))],
                None
            )
            .is_err()
    );
    assert_eq!(f.renderer.owner_world_aabb(owner), original);
    assert!(
        f.picked(&ray),
        "failed edit removed or hid the original mesh"
    );
    assert!(
        f.renderer
            .rebuild_shell(&mut f.assets, &broken_shell)
            .is_err()
    );
    assert_eq!(f.renderer.owner_world_aabb(owner), original);
    assert!(f.picked(&ray));
    f.frame()?;
    f.renderer.apply_scene_deltas(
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
    let before = f.renderer.owner_world_aabb(SceneOwner::Placed(f.spec.id));
    fail_next(FailurePoint::Delta(2));
    assert!(
        f.renderer
            .apply_scene_deltas(&mut f.assets, &deltas, None)
            .is_err()
    );
    assert_eq!(
        f.renderer.owner_world_aabb(SceneOwner::Placed(f.spec.id)),
        before
    );
    assert!(f.picked(&ray));
    f.renderer
        .apply_scene_deltas(&mut f.assets, &deltas, None)?;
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
    f.renderer.scene_gpu.env.env_map_path = Some("test/previous-zone.tex".into());
    let old = f.renderer.scene_gpu.reflection_srv.clone();
    let ray = f.ray();
    fail_next(FailurePoint::Rebuild);
    assert!(f.renderer.rebuild_shell(&mut f.assets, &f.input).is_err());
    assert_eq!(old.as_raw(), f.renderer.scene_gpu.reflection_srv.as_raw());
    assert!(f.picked(&ray));
    f.frame()?;
    f.renderer.rebuild_shell(&mut f.assets, &f.input)?;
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
    let rt = f.renderer.scene_gpu.live_edit.as_mut().unwrap();
    let good = rt
        .fixture_mounts
        .iter()
        .find(|m| m.slot == slot && !m.default_sgb.is_empty())
        .expect("small room window")
        .clone();
    let mut bad = good.clone();
    bad.default_sgb = "test/missing-second-window.sgb".into();
    rt.fixture_mounts = vec![good.clone(), bad];
    let owner = SceneOwner::Fixture(slot);
    let before = f.renderer.owner_instance_count(owner);
    let collision = f.renderer.shell_collision().triangles.clone();
    assert!(before > 0);
    let change = SceneDelta::SetFixtureStyle {
        slot,
        fixture_id: 0,
        stain: 0,
    };
    assert!(
        f.renderer
            .apply_scene_deltas(&mut f.assets, std::slice::from_ref(&change), None)
            .is_err()
    );
    assert_eq!(f.renderer.owner_instance_count(owner), before);
    assert_eq!(f.renderer.shell_collision().triangles, collision);
    f.renderer
        .scene_gpu
        .live_edit
        .as_mut()
        .unwrap()
        .fixture_mounts = vec![good];
    f.renderer
        .apply_scene_deltas(&mut f.assets, &[change], None)?;
    f.renderer
        .scene_gpu
        .live_edit
        .as_mut()
        .unwrap()
        .fixture_mounts[0]
        .default_sgb
        .clear();
    f.renderer.apply_scene_deltas(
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
