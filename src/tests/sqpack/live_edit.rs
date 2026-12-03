use anyhow::Result;
use glam::Vec3;

use crate::assets::GameAssets;
use crate::db::{FurnitureObjectData, StoredHouseExterior, StoredHouseInterior};
use crate::editor::delta::{ObjectBuildSpec, SceneDelta, ShellRebuildReason};
use crate::editor::document::{AtmosphereSettings, Transform3D};
use crate::editor::picking::PickRay;
use crate::editor::scene_adapter::{SceneInput, SceneInputObject};
use crate::housing_assets::HousingAssetTables;
use crate::housing_live::HousingLiveRuntime;
use crate::housing_live::pick_cache::PICK_CACHE_MAX_BYTES;
use crate::housing_scene::ids::{FixtureSlot, HouseSize, ObjectId, SceneOwner, ZoneScope};
use crate::renderer::camera::Camera;
use crate::renderer::{AtmosphereOptions, RenderOptions, Renderer, SceneFilterOptions};
use crate::tests::fixtures::game_dir;

fn pick_two_valid_furniture_catalog_ids(assets: &GameAssets) -> (u16, u16) {
    let housing = HousingAssetTables::load(assets).expect("load housing tables");
    let mut entries: Vec<(u16, u16, String)> = housing
        .furniture
        .iter()
        .filter(|(_, entry)| entry.employment_npc_list_id().is_none() && entry.model_key > 0)
        .map(|(&cat_id, entry)| (entry.model_key, cat_id, entry.sgb_path()))
        .filter(|(_, _, path)| assets.exists(path))
        .collect();
    entries.sort_unstable_by_key(|(model_key, cat_id, _)| (*model_key, *cat_id));
    let first = entries
        .first()
        .expect("at least one valid indoor furniture catalog_id")
        .1;
    let second = entries
        .iter()
        .find(|(_, cat_id, _)| *cat_id != first)
        .expect("at least two valid indoor furniture catalog_ids")
        .1;
    (first, second)
}

fn find_valid_wall_fixture(assets: &GameAssets) -> u32 {
    let housing = HousingAssetTables::load(assets).expect("load housing tables");
    let mut ids: Vec<u32> = housing
        .interior_fixtures
        .iter()
        .filter(|&(&id, e)| {
            e.category == 9
                && e.model_key > 0
                && housing
                    .interior_fixture_mtrl(id, 9)
                    .is_some_and(|p| assets.exists(&p))
        })
        .map(|(&id, _)| id)
        .collect();
    ids.sort_unstable();
    ids.into_iter()
        .next()
        .expect("expected valid HousingInterior wall fixture")
}

fn find_valid_chandelier_fixture(assets: &GameAssets) -> u32 {
    let housing = HousingAssetTables::load(assets).expect("load housing tables");
    let mut ids: Vec<u32> = housing
        .interior_fixtures
        .iter()
        .filter(|&(&id, e)| {
            e.category == 11
                && e.model_key > 0
                && housing
                    .interior_chandelier_sgb(id)
                    .is_some_and(|p| assets.exists(&p))
        })
        .map(|(&id, _)| id)
        .collect();
    ids.sort_unstable();
    ids.into_iter()
        .next()
        .expect("expected valid HousingInterior chandelier fixture")
}

fn verify_tier1_and_picking(
    renderer: &mut Renderer,
    live: &mut HousingLiveRuntime,
    assets: &mut GameAssets,
    camera: &Camera,
    options: &mut RenderOptions,
    id1: ObjectId,
) -> Result<()> {
    let moved_transform = Transform3D {
        pos: [1.2, 0.0, -0.8],
        rotation_rad: 0.65,
    };
    live.apply_scene_deltas(
        renderer,
        assets,
        &[
            SceneDelta::BeginDrag {
                scope: ZoneScope::Interior,
                ids: vec![id1],
            },
            SceneDelta::SetTransform {
                scope: ZoneScope::Interior,
                id: id1,
                transform: moved_transform,
                teleport: false,
            },
        ],
        None,
    )?;
    renderer.render(camera, *options)?;

    live.apply_scene_deltas(
        renderer,
        assets,
        &[
            SceneDelta::EndDrag {
                scope: ZoneScope::Interior,
                ids: vec![id1],
            },
            SceneDelta::SetStain {
                scope: ZoneScope::Interior,
                id: id1,
                stain: 31,
            },
            SceneDelta::SetStain {
                scope: ZoneScope::Interior,
                id: id1,
                stain: 0,
            },
            SceneDelta::UpdateAtmosphere(AtmosphereSettings {
                light_level: 2,
                enable_ssao: true,
                eorzea_hour: 15.0,
                weather_id: None,
            }),
        ],
        None,
    )?;
    let atmo = live
        .take_pending_atmosphere()
        .expect("UpdateAtmosphere should record pending settings");
    assert_eq!(atmo.light_level, 2);
    options.atmosphere.light_level = atmo.light_level;
    renderer.render(camera, *options)?;

    let (bmin, bmax) = renderer
        .owner_world_aabb(SceneOwner::Placed(id1).to_owner_tag())
        .expect("moved item must have valid world AABB");
    let center = (bmin + bmax) * 0.5;
    let ray_origin = center + Vec3::new(0.0, 3.0, 3.0);
    let pick_ray = PickRay {
        origin: ray_origin,
        dir: (center - ray_origin).normalize(),
    };
    let hits = live.pick_ray(renderer, assets, &pick_ray, false);
    assert!(
        hits.iter().any(|h| h.owner == SceneOwner::Placed(id1)),
        "pick_ray must hit moved Placed(id1); got {hits:?}"
    );
    assert!(
        live.pick_cache_bytes() > 0 && live.pick_cache_bytes() <= PICK_CACHE_MAX_BYTES,
        "PickMeshCache must lazily populate within 16 MiB cap: {}",
        live.pick_cache_bytes()
    );

    let surface_hit = live.surface_raycast(
        renderer,
        assets,
        &pick_ray,
        &[],
        options.scene.show_furniture,
    );
    assert!(
        surface_hit.is_some(),
        "surface_raycast must hit scene geometry"
    );

    let view_proj = camera.projection_matrix(256.0 / 144.0) * camera.view_matrix();
    let marquee_ids = live.marquee_select(
        renderer,
        view_proj,
        [0.0, 0.0],
        [256.0, 144.0],
        [256.0, 144.0],
        options.scene.show_furniture,
    );
    assert!(
        marquee_ids.contains(&id1),
        "full-viewport marquee must include visible Placed(id1)"
    );
    verify_global_furniture_visibility(renderer, live, assets, camera, *options, &pick_ray, id1)?;

    live.apply_scene_deltas(
        renderer,
        assets,
        &[SceneDelta::SetHidden {
            scope: ZoneScope::Interior,
            id: id1,
            hidden: true,
        }],
        None,
    )?;
    renderer.render(camera, *options)?;
    let hidden_hits = live.pick_ray(renderer, assets, &pick_ray, false);
    assert!(
        hidden_hits
            .iter()
            .all(|h| h.owner != SceneOwner::Placed(id1)),
        "hidden item must not be picked"
    );
    live.apply_scene_deltas(
        renderer,
        assets,
        &[SceneDelta::SetHidden {
            scope: ZoneScope::Interior,
            id: id1,
            hidden: false,
        }],
        None,
    )?;
    renderer.render(camera, *options)?;
    Ok(())
}

fn verify_global_furniture_visibility(
    renderer: &mut Renderer,
    live: &mut HousingLiveRuntime,
    assets: &mut GameAssets,
    camera: &Camera,
    mut options: RenderOptions,
    ray: &PickRay,
    placed: ObjectId,
) -> Result<()> {
    let viewport = [256.0, 144.0];
    let view_proj = camera.projection_matrix(viewport[0] / viewport[1]) * camera.view_matrix();
    let owner = SceneOwner::Placed(placed);
    let shell_front = live
        .surface_raycast_front_face(renderer, assets, ray, &[owner], true)
        .expect("room front face behind the placed item");
    for show_furniture in [true, false, true] {
        options.scene.show_furniture = show_furniture;
        renderer.render(camera, options)?;
        let clicked = live.pick_viewport_ray(renderer, assets, ray, options.scene.show_furniture);
        let shell = clicked
            .first_shell_hit
            .expect("room surface behind the item");
        let marquee = live.marquee_select(
            renderer,
            view_proj,
            [0.0, 0.0],
            viewport,
            viewport,
            options.scene.show_furniture,
        );
        let snap = live
            .surface_raycast(renderer, assets, ray, &[], options.scene.show_furniture)
            .expect("snap surface");
        let wall_probe = live.surface_raycast_front_face(
            renderer,
            assets,
            ray,
            &[],
            options.scene.show_furniture,
        );
        assert_eq!(
            (
                clicked.placed_hits.iter().any(|hit| hit.owner == owner),
                marquee.contains(&placed),
                snap.owner == owner,
            ),
            (show_furniture, show_furniture, show_furniture),
            "click, area selection, and surface snapping must follow the active view",
        );
        if !show_furniture {
            assert_eq!(snap.owner, shell.owner);
            assert_eq!(wall_probe, Some(shell_front));
        }
    }
    Ok(())
}

fn verify_tier2_splice(
    renderer: &mut Renderer,
    live: &mut HousingLiveRuntime,
    assets: &mut GameAssets,
    camera: &Camera,
    options: RenderOptions,
    id2: ObjectId,
    catalogs: (u16, u16),
) -> Result<()> {
    let (cat_a, cat_b) = catalogs;
    let add_spec = ObjectBuildSpec {
        id: id2,
        scope: ZoneScope::Interior,
        catalog_id: cat_b,
        world: Transform3D {
            pos: [-1.4, 0.0, 0.5],
            rotation_rad: -0.4,
        }
        .to_mat4(),
        stain: 0,
        material_item_key: 0,
        object_data: FurnitureObjectData::default(),
        sgb_state: 0,
        hidden: false,
        vfx_disabled: false,
    };
    let tag2 = SceneOwner::Placed(id2).to_owner_tag();
    live.apply_scene_deltas(
        renderer,
        assets,
        &[SceneDelta::AddObject(Box::new(add_spec.clone()))],
        None,
    )?;
    assert!(
        renderer.owner_instance_count(tag2) > 0,
        "AddObject must splice new instances into SceneGpuData"
    );
    renderer.render(camera, options)?;

    let replace_spec = ObjectBuildSpec {
        catalog_id: cat_a,
        stain: 31,
        sgb_state: 1,
        ..add_spec
    };
    live.apply_scene_deltas(
        renderer,
        assets,
        &[SceneDelta::ReplaceObject(Box::new(replace_spec))],
        None,
    )?;
    assert!(renderer.owner_instance_count(tag2) > 0);
    renderer.render(camera, options)?;

    live.apply_scene_deltas(
        renderer,
        assets,
        &[SceneDelta::RemoveObject {
            scope: ZoneScope::Interior,
            id: id2,
        }],
        None,
    )?;
    assert_eq!(renderer.owner_instance_count(tag2), 0);
    renderer.render(camera, options)?;
    Ok(())
}

fn verify_tier3_fixtures_and_rebuild(
    renderer: &mut Renderer,
    live: &mut HousingLiveRuntime,
    assets: &mut GameAssets,
    camera: &Camera,
    options: RenderOptions,
    initial_input: &SceneInput,
    fixtures: (u32, u32),
) -> Result<()> {
    let (wall_fixture_id, chandelier_fixture_id) = fixtures;
    let id1 = initial_input.objects[0].id;
    let tag1 = SceneOwner::Placed(id1).to_owner_tag();
    live.apply_scene_deltas(
        renderer,
        assets,
        &[
            SceneDelta::SetFixtureStyle {
                slot: FixtureSlot::GroundWalls,
                fixture_id: wall_fixture_id,
                stain: 0,
            },
            SceneDelta::SetFixtureStyle {
                slot: FixtureSlot::GroundChandelier,
                fixture_id: chandelier_fixture_id,
                stain: 0,
            },
            SceneDelta::SetFixtureStain {
                slot: FixtureSlot::InteriorWindow,
                stain: 31,
            },
        ],
        None,
    )?;
    renderer.render(camera, options)?;

    let mut rebuilt_input = initial_input.clone();
    rebuilt_input.territory_id = 282;
    rebuilt_input.interior = StoredHouseInterior {
        ground_walls: wall_fixture_id,
        ground_chandelier: chandelier_fixture_id,
        ..StoredHouseInterior::default()
    };
    live.apply_scene_deltas(
        renderer,
        assets,
        &[SceneDelta::RebuildShell {
            reason: ShellRebuildReason::DistrictChanged,
        }],
        Some(&rebuilt_input),
    )?;
    renderer.render(camera, options)?;
    assert!(renderer.owner_instance_count(tag1) > 0);

    live.rebuild_shell(renderer, assets, initial_input)?;
    renderer.render(camera, options)?;
    let (rb_min, rb_max) = renderer
        .owner_world_aabb(tag1)
        .expect("id1 AABB after rebuild_shell");
    let rb_center = (rb_min + rb_max) * 0.5;
    let rb_origin = rb_center + Vec3::new(0.0, 2.5, 2.5);
    let rb_ray = PickRay {
        origin: rb_origin,
        dir: (rb_center - rb_origin).normalize(),
    };
    let rb_hits = live.pick_ray(renderer, assets, &rb_ray, false);
    assert!(
        rb_hits.iter().any(|h| h.owner == SceneOwner::Placed(id1)),
        "pick_ray must still hit Placed(id1) after warm RebuildShell; got {rb_hits:?}"
    );

    // Sub-floor occlusion check: move a placed item below the ground floor and cast a downward ray
    // from inside the room through the floor toward that item. The floor must occlude it.
    let sub_floor_id = ObjectId::new(99).expect("non-zero ObjectId");
    let sub_spec = ObjectBuildSpec {
        id: sub_floor_id,
        scope: ZoneScope::Interior,
        catalog_id: initial_input.objects[0].catalog_id,
        world: Transform3D {
            pos: [0.0, -2.5, 0.0],
            rotation_rad: 0.0,
        }
        .to_mat4(),
        stain: 0,
        material_item_key: 0,
        object_data: FurnitureObjectData::default(),
        sgb_state: 0,
        hidden: false,
        vfx_disabled: false,
    };
    live.apply_scene_deltas(
        renderer,
        assets,
        &[SceneDelta::AddObject(Box::new(sub_spec))],
        None,
    )?;
    renderer.render(camera, options)?;

    let down_through_floor = PickRay {
        origin: Vec3::new(0.0, 2.0, 0.0),
        dir: -Vec3::Y,
    };
    let occluded = live.pick_viewport_ray(
        renderer,
        assets,
        &down_through_floor,
        options.scene.show_furniture,
    );
    assert!(
        occluded
            .placed_hits
            .iter()
            .all(|h| h.owner != SceneOwner::Placed(sub_floor_id)),
        "sub-floor item must be occluded by interior ground floor; got {occluded:?}"
    );
    assert!(
        matches!(
            occluded.first_shell_hit.map(|h| h.owner),
            Some(SceneOwner::Fixture(FixtureSlot::GroundFloor) | SceneOwner::Shell)
        ),
        "expected floor/shell hit when clicking floor over sub-floor item; got {:?}",
        occluded.first_shell_hit
    );

    verify_marquee_depth_occlusion(
        (renderer, live),
        assets,
        camera,
        options,
        (id1, sub_floor_id),
        initial_input.objects[0].catalog_id,
    )?;

    live.apply_scene_deltas(
        renderer,
        assets,
        &[SceneDelta::RemoveObject {
            scope: ZoneScope::Interior,
            id: sub_floor_id,
        }],
        None,
    )?;
    Ok(())
}

fn find_lightshaft_furniture_catalog_id(assets: &mut GameAssets) -> u16 {
    let housing = HousingAssetTables::load(assets).expect("load housing tables");
    let mut candidates: Vec<(u16, String)> = housing
        .furniture
        .iter()
        .filter(|(_, entry)| entry.employment_npc_list_id().is_none() && entry.model_key > 0)
        .map(|(&cat_id, entry)| (cat_id, entry.sgb_path()))
        .collect();
    candidates.sort_unstable_by_key(|(cat_id, _)| *cat_id);

    let mut nested = Vec::new();
    for (cat_id, sgb_path) in candidates {
        let Some(bytes) = assets.try_read_bytes(&sgb_path) else {
            continue;
        };
        nested.clear();
        if crate::catalog::sgb_scan::scan_sgb_bytes(&bytes, &mut nested).has_lightshaft {
            return cat_id;
        }
    }
    panic!("expected at least one 7.58 furniture item with a lightshaft mesh");
}

fn project_px(view_proj: glam::Mat4, world: Vec3, viewport: [f32; 2]) -> [f32; 2] {
    let c = view_proj * world.extend(1.0);
    let ndc_x = c.x / c.w;
    let ndc_y = c.y / c.w;
    [
        (ndc_x * 0.5 + 0.5) * viewport[0],
        (0.5 - ndc_y * 0.5) * viewport[1],
    ]
}

fn spawn_test_spec(id: ObjectId, catalog_id: u16, pos: [f32; 3], rot: f32) -> ObjectBuildSpec {
    ObjectBuildSpec {
        id,
        scope: ZoneScope::Interior,
        catalog_id,
        world: Transform3D {
            pos,
            rotation_rad: rot,
        }
        .to_mat4(),
        stain: 0,
        material_item_key: 0,
        object_data: FurnitureObjectData::default(),
        sgb_state: 0,
        hidden: false,
        vfx_disabled: false,
    }
}

fn verify_marquee_depth_occlusion(
    (renderer, live): (&mut Renderer, &mut HousingLiveRuntime),
    assets: &mut GameAssets,
    camera: &Camera,
    options: RenderOptions,
    (visible_id, sub_floor_id): (ObjectId, ObjectId),
    catalog_id: u16,
) -> Result<()> {
    let wall_hit = live
        .surface_raycast_front_face(
            renderer,
            assets,
            &PickRay {
                origin: Vec3::new(0.0, 1.2, 0.0),
                dir: -Vec3::Z,
            },
            &[],
            false,
        )
        .expect("interior back wall hit");
    let visible_tag = SceneOwner::Placed(visible_id).to_owner_tag();
    let (v_min, v_max) = renderer
        .owner_world_aabb(visible_tag)
        .expect("visible_id AABB");
    let rotated_half_depth = ((v_max.x - v_min.x).hypot(v_max.z - v_min.z)) * 0.5;
    let tight_z = wall_hit.world_pos.z - rotated_half_depth - 0.08;

    let behind_wall_id = ObjectId::new(100).expect("non-zero ObjectId");
    let tight_behind_id = ObjectId::new(101).expect("non-zero ObjectId");
    let shaft_win_id = ObjectId::new(102).expect("non-zero ObjectId");
    let shaft_cat = find_lightshaft_furniture_catalog_id(assets);

    live.apply_scene_deltas(
        renderer,
        assets,
        &[
            SceneDelta::AddObject(Box::new(spawn_test_spec(
                behind_wall_id,
                catalog_id,
                [0.0, 0.5, wall_hit.world_pos.z - 6.0],
                0.0,
            ))),
            SceneDelta::AddObject(Box::new(spawn_test_spec(
                tight_behind_id,
                catalog_id,
                [0.0, 0.5, tight_z],
                std::f32::consts::FRAC_PI_4,
            ))),
            // Place near camera so old +-4.5m lightshaft culling inflation would catch every drag.
            SceneDelta::AddObject(Box::new(spawn_test_spec(
                shaft_win_id,
                shaft_cat,
                [-3.0, 1.5, 3.0],
                0.0,
            ))),
        ],
        None,
    )?;
    renderer.render(camera, options)?;

    let (shaft_min, shaft_max) = renderer
        .owner_world_aabb(SceneOwner::Placed(shaft_win_id).to_owner_tag())
        .expect("lightshaft window handle AABB");
    let shaft_diag = (shaft_max - shaft_min).length();
    assert!(
        shaft_diag < 6.5,
        "handle AABB must exclude +-4.5m lightshaft inflation; got diag={shaft_diag}"
    );

    let viewport = [256.0f32, 144.0];
    let view_proj = camera.projection_matrix(viewport[0] / viewport[1]) * camera.view_matrix();
    let visible = live.marquee_select(renderer, view_proj, [0.0, 0.0], viewport, viewport, true);
    assert!(
        visible.contains(&visible_id),
        "visible room item must remain selected by marquee; got {visible:?}"
    );
    assert!(
        !visible.contains(&behind_wall_id) && !visible.contains(&tight_behind_id),
        "items behind back wall must be occluded in normal marquee selection; got {visible:?}"
    );
    assert!(
        !visible.contains(&sub_floor_id),
        "item beneath floor must be occluded in normal marquee selection; got {visible:?}"
    );

    // Small drag over bare upper-left back wall away from visible_id must select nothing.
    let bare_wall = live.marquee_select(
        renderer,
        view_proj,
        [44.0, 22.0],
        [76.0, 54.0],
        viewport,
        true,
    );
    assert!(
        bare_wall.is_empty(),
        "small marquee on bare wall must select 0 objects; got {bare_wall:?}"
    );

    // Small drag centered directly over visible_id selects only visible_id.
    let (v_min, v_max) = renderer
        .owner_world_aabb(visible_tag)
        .expect("visible_id AABB");
    let v_px = project_px(view_proj, (v_min + v_max) * 0.5, viewport);
    let over_item = live.marquee_select(
        renderer,
        view_proj,
        [v_px[0] - 12.0, v_px[1] - 12.0],
        [v_px[0] + 12.0, v_px[1] + 12.0],
        viewport,
        true,
    );
    assert_eq!(over_item, vec![visible_id]);

    // Wireframe mode (`debug_mode == 7`) bypasses opaque depth culling and falls back to frustum.
    let wireframe_opts = RenderOptions {
        scene: SceneFilterOptions {
            debug_mode: 7,
            ..options.scene
        },
        ..options
    };
    renderer.render(camera, wireframe_opts)?;
    let wireframe = live.marquee_select(renderer, view_proj, [0.0, 0.0], viewport, viewport, true);
    assert!(
        wireframe.contains(&behind_wall_id),
        "behind_wall_id must sit inside the camera frustum / wireframe marquee; got {wireframe:?}"
    );

    live.apply_scene_deltas(
        renderer,
        assets,
        &[
            SceneDelta::RemoveObject {
                scope: ZoneScope::Interior,
                id: behind_wall_id,
            },
            SceneDelta::RemoveObject {
                scope: ZoneScope::Interior,
                id: tight_behind_id,
            },
            SceneDelta::RemoveObject {
                scope: ZoneScope::Interior,
                id: shaft_win_id,
            },
        ],
        None,
    )?;
    renderer.render(camera, options)?;
    Ok(())
}

#[test]
fn sqpack_758_live_edit_tier1_tier2_tier3_and_picking() -> Result<()> {
    let dir = game_dir();
    assert!(dir.exists(), "Required fixture missing: {}", dir.display());

    let mut assets = GameAssets::open(dir)?;
    // Dropping redundant physis SqPackResource must never break live-edit mutations.
    assets.drop_excel_reader();
    let housing = HousingAssetTables::load(&assets)?;
    let sample_yard_id = *housing
        .yard_objects
        .keys()
        .next()
        .expect("7.58 HousingYardObject table populated");
    let yard_sgb = housing
        .yard_object_sgb_path(sample_yard_id)
        .expect("yard object SGB path");
    assert!(yard_sgb.starts_with("bgcommon/hou/outdoor/general/"));

    let catalogs = pick_two_valid_furniture_catalog_ids(&assets);
    let fixtures = (
        find_valid_wall_fixture(&assets),
        find_valid_chandelier_fixture(&assets),
    );
    let id1 = ObjectId::new(1).expect("non-zero ObjectId");
    let id2 = ObjectId::new(2).expect("non-zero ObjectId");

    let initial_input = SceneInput {
        territory_id: 342,
        scope: ZoneScope::Interior,
        size: HouseSize::Small,
        is_single_room: false,
        light_level: 0,
        enable_ssao: true,
        interior: StoredHouseInterior::default(),
        exterior: StoredHouseExterior::default(),
        exterior_entrance: crate::housing_scene::ids::ExteriorEntrance::FrontCenter,
        exterior_surroundings: crate::housing_scene::ids::ExteriorSurroundings::FlatStudio,
        objects: vec![SceneInputObject {
            id: id1,
            catalog_id: catalogs.0,
            transform: Transform3D {
                pos: [0.0, 0.0, 0.0],
                rotation_rad: 0.0,
            },
            stain: 0,
            material_item_key: 0,
            sgb_state: 0,
            object_data: FurnitureObjectData::default(),
            hidden: false,
            vfx_disabled: false,
        }],
    };

    let scene = crate::housing_scene::build_from_input(&mut assets, &initial_input)?;
    let mut live = HousingLiveRuntime::new(&assets, &scene)?;
    let mut renderer = Renderer::new_interactive(None, 256, 144, &mut assets, &scene)?;
    assert!(renderer.is_dynamic_scene_enabled());
    assert!(
        renderer.owner_instance_count(SceneOwner::Placed(id1).to_owner_tag()) > 0,
        "initial placed item must be indexed in DynamicSceneRuntime"
    );

    let mut options = RenderOptions {
        atmosphere: AtmosphereOptions {
            is_indoor: true,
            ..Default::default()
        },
        scene: SceneFilterOptions {
            enable_sgb_anim: false,
            ..Default::default()
        },
        ..RenderOptions::default()
    };
    let camera = Camera::look_at(Vec3::new(0.0, 2.2, 4.5), Vec3::new(0.0, 0.6, 0.0));
    renderer.render(&camera, options)?;

    verify_tier1_and_picking(
        &mut renderer,
        &mut live,
        &mut assets,
        &camera,
        &mut options,
        id1,
    )?;
    verify_tier2_splice(
        &mut renderer,
        &mut live,
        &mut assets,
        &camera,
        options,
        id2,
        catalogs,
    )?;
    verify_tier3_fixtures_and_rebuild(
        &mut renderer,
        &mut live,
        &mut assets,
        &camera,
        options,
        &initial_input,
        fixtures,
    )?;

    renderer.finish_gpu()?;
    Ok(())
}
