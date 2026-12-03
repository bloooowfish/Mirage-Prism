use anyhow::Result;
use glam::Vec3;
use windows::Win32::Graphics::Direct3D11::ID3D11Device;

use crate::assets::GameAssets;
use crate::assets::env::EvaluatedEnv;
use crate::housing_scene::{self, InteriorOverrides};
use crate::renderer::omni_shadow::test_hooks::{
    OmniShadowBank, ShadowChanges, ShadowScene, ShadowTexture, ShadowWriter, assign_ranked,
    create_black_cube_array_srv, create_depth_target, rank_visible_shadow_candidates,
    rank_visible_shadow_candidates_for_env, target_spec_for_light,
};
use crate::renderer::omni_shadow::{
    BakedLocalShadow, BakedShadowKind, MAX_OMNI_SHADOWS, compute_plane_skew,
};
use crate::renderer::{
    AtmosphereOptions, RenderOptions, Renderer, SceneFilterOptions, camera::Camera,
};
use crate::scene::{Scene, SceneLightShape};

fn load_estate() -> Result<(GameAssets, Scene)> {
    let db = crate::tests::fixtures::db_path();
    let mut assets = GameAssets::open(crate::tests::fixtures::game_dir())?;
    let scene = housing_scene::build_estate(
        &mut assets,
        Some(db),
        34_000_003,
        false,
        None,
        &InteriorOverrides::default(),
        0,
    )?;
    Ok((assets, scene))
}

const CAMERAS: [Vec3; 2] = [Vec3::new(-3.5, 2.8, 1.0), Vec3::new(-12.5, 1.5, -5.5)];

#[test]
fn sqpack_shadow_layout_tracks_camera_and_furniture() -> Result<()> {
    let (_, scene) = load_estate()?;
    let mut owners = [None; MAX_OMNI_SHADOWS];
    for show in [true, false, true] {
        for camera in CAMERAS {
            let ranked = rank_visible_shadow_candidates(&scene.point_lights, camera, show);
            let layout = assign_ranked(&ranked, &owners);
            let mut by_rank: Vec<_> = layout.iter().flatten().copied().collect();
            by_rank.sort_unstable_by_key(|(_, rank)| *rank);
            assert_eq!(
                by_rank.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
                ranked
            );
            for (i, slot) in layout.iter().enumerate() {
                if let Some((id, _)) = slot {
                    if let Some(previous) = owners.iter().position(|o| *o == Some(*id)) {
                        assert_eq!(i, previous);
                    }
                    assert!(show || !scene.point_lights[*id].from_furniture);
                }
            }
            owners = layout.map(|s| s.map(|(id, _)| id));
        }
    }
    let mut light = scene
        .point_lights
        .iter()
        .find(|l| l.shape == SceneLightShape::Point)
        .unwrap()
        .clone();
    light.owner_furniture_id = Some(71);
    let old = (light.position - Vec3::ONE, light.position + Vec3::ONE);
    let far = (old.0 + Vec3::splat(500.0), old.1 + Vec3::splat(500.0));
    for (from, to) in [(old, far), (far, old)] {
        let mut changes = ShadowChanges::default();
        changes.caster(Some(72), Some(from), Some(to));
        assert!(changes.affects(0, &light));
        changes.clear();
        changes.caster(Some(71), Some(from), Some(to));
        assert!(!changes.affects(0, &light));
    }
    Ok(())
}

fn assert_published(renderer: &Renderer, camera: Vec3, show: bool, env: &EvaluatedEnv) {
    let lights = renderer.scene_lights_for_test();
    let expected = rank_visible_shadow_candidates_for_env(lights, camera, show, env);
    for (rank, &id) in expected.iter().enumerate() {
        let e = renderer
            .omni_shadow_for_light(id)
            .expect("ranked light must own a completed map");
        assert_eq!(e.light_idx, id);
        assert_eq!(e.owner_furniture_id, lights[id].owner_furniture_id);
        assert_eq!(e.tier0_slot, (rank < 4).then_some(rank));
        let spec = target_spec_for_light(&lights[id], e.tier0_slot);
        assert_eq!((e.kind, e.resolution[0] as u32), spec);
    }
    for id in 0..lights.len() {
        if !expected.contains(&id) && expected.len() == MAX_OMNI_SHADOWS {
            assert!(renderer.omni_shadow_for_light(id).is_none());
        }
    }
}

#[test]
fn stage3_ward_low_lights_share_the_same_twenty_shadow_slots_after_render() -> Result<()> {
    use crate::editor::document::PresetDocument;
    use crate::editor::scene_adapter::SceneInput;
    use crate::housing_scene::ids::{ExteriorSurroundings, HouseSize, HousingDistrict, ZoneScope};
    let mut assets = GameAssets::open(crate::tests::fixtures::game_dir())?;
    for (district, plot_number, size, total) in [
        (HousingDistrict::Mist, 1, HouseSize::Medium, 192),
        (HousingDistrict::Empyreum, 60, HouseSize::Large, 510),
    ] {
        let mut doc = PresetDocument::default();
        doc.shell.active_scope = ZoneScope::Exterior;
        doc.shell.size = size;
        doc.shell.district = district;
        doc.exterior
            .get_or_insert_with(Default::default)
            .surroundings = ExteriorSurroundings::Ward {
            district,
            plot_number,
        };
        let scene = housing_scene::build_from_input(&mut assets, &SceneInput::from_preset(&doc))?;
        assert_eq!(scene.point_lights.len(), total);
        let mut renderer = Renderer::new(None, 256, 144, &mut assets, &scene)?;
        let options = RenderOptions {
            atmosphere: AtmosphereOptions {
                is_indoor: false,
                eorzea_hour: 12.0,
                ..Default::default()
            },
            scene: SceneFilterOptions {
                enable_sgb_anim: false,
                ..Default::default()
            },
            ..Default::default()
        };
        for pos in [Vec3::new(0.0, 3.2, 10.5), Vec3::new(14.0, 7.0, 16.0)] {
            let camera = Camera::look_at(pos, Vec3::new(0.0, 1.0, -3.0));
            renderer.set_synthetic_elapsed(Some(0.0));
            renderer.render(&camera, options)?;
            renderer.finish_gpu()?;
            let lights = renderer.scene_lights_for_test();
            let env = scene
                .env
                .evaluate_at(options.atmosphere.eorzea_hour, camera.pos);
            assert_eq!(
                rank_visible_shadow_candidates_for_env(lights, pos, true, &env).len(),
                MAX_OMNI_SHADOWS
            );
            assert_published(&renderer, pos, true, &env);
            assert!(renderer.last_draw_calls() > 0);
        }
    }
    Ok(())
}

#[test]
fn graphics_estate_shadows_drain_and_stay_idle_for_120_frames() -> Result<()> {
    let (mut assets, scene) = load_estate()?;
    let mut renderer = Renderer::new(None, 192, 128, &mut assets, &scene)?;
    let mut options = RenderOptions {
        scene: SceneFilterOptions {
            enable_sgb_anim: false,
            ..Default::default()
        },
        atmosphere: AtmosphereOptions {
            is_indoor: scene.env.is_indoor_housing,
            eorzea_hour: 16.5,
            ..Default::default()
        },
        ..RenderOptions::default()
    };
    let mut camera = Camera::look_at(CAMERAS[0], CAMERAS[1]);
    let env_cam0 = scene
        .env
        .evaluate_at(options.atmosphere.eorzea_hour, CAMERAS[0]);
    let env_cam1 = scene
        .env
        .evaluate_at(options.atmosphere.eorzea_hour, CAMERAS[1]);
    renderer.render(&camera, options)?;
    assert_published(&renderer, camera.pos, true, &env_cam0);
    assert!(
        renderer
            .omni_shadow_ready_entries()
            .into_iter()
            .all(|e| e.fade == 0.0)
    );
    let lights = renderer.scene_lights_for_test();
    for e in renderer
        .omni_shadow_ready_entries()
        .into_iter()
        .filter(|e| e.kind == BakedShadowKind::Plane)
    {
        let env = scene
            .env
            .evaluate_at(options.atmosphere.eorzea_hour, camera.pos);
        let expected = compute_plane_skew(&lights[e.light_idx], &env).1;
        assert!(expected.abs_diff_eq(e.light_dir, 1e-5));
    }
    camera.pos = CAMERAS[1];
    let mut baked = 0;
    for _ in 0..MAX_OMNI_SHADOWS {
        renderer.render(&camera, options)?;
        assert!(renderer.omni_shadow_last_bake_count() <= 2);
        baked += renderer.omni_shadow_last_bake_count();
        if !renderer.omni_shadow_has_pending_refresh() {
            break;
        }
    }
    assert!(baked > 0, "camera movement must replace at least one map");
    assert_published(&renderer, camera.pos, true, &env_cam1);
    // Advance two actual SGB poses before restoring the static pose and the interactive budget.
    options.scene.enable_sgb_anim = true;
    for t in [2.0, 3.0] {
        renderer.set_synthetic_elapsed(Some(t));
        renderer.render(&camera, options)?;
    }
    options.scene.enable_sgb_anim = false;
    renderer.set_synthetic_elapsed(None);
    for _ in 0..MAX_OMNI_SHADOWS {
        renderer.render(&camera, options)?;
        assert!(renderer.omni_shadow_last_bake_count() <= 2);
        if !renderer.omni_shadow_has_pending_refresh() {
            break;
        }
    }
    assert!(!renderer.omni_shadow_has_pending_refresh());
    for _ in 0..120 {
        renderer.render(&camera, options)?;
        assert_eq!(renderer.omni_shadow_last_bake_count(), 0);
    }
    renderer.set_synthetic_elapsed(Some(3.0));
    camera.pos = CAMERAS[0];
    renderer.render(&camera, options)?;
    assert!(!renderer.omni_shadow_has_pending_refresh());
    assert_published(&renderer, camera.pos, true, &env_cam0);
    options.scene.show_furniture = false;
    renderer.render(&camera, options)?;
    assert_published(&renderer, camera.pos, false, &env_cam0);
    for (id, l) in renderer
        .scene_lights_for_test()
        .iter()
        .enumerate()
        .filter(|(_, l)| l.from_furniture)
    {
        assert!(
            renderer.omni_shadow_for_light(id).is_none(),
            "{:?}",
            l.position
        );
    }
    renderer.finish_gpu()?;
    eprintln!(
        "Local shadow camera transition submitted {baked} maps; 120 stationary frames submitted zero."
    );
    Ok(())
}

#[test]
fn graphics_estate_tier_swaps_never_unpublish_under_caster_load() -> Result<()> {
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0};
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_CREATE_DEVICE_FLAG, D3D11_SDK_VERSION, D3D11CreateDevice,
    };

    struct CountingWriter {
        device: ID3D11Device,
    }
    impl ShadowWriter for CountingWriter {
        fn create_target(&self, size: u32) -> Result<ShadowTexture> {
            create_depth_target(&self.device, size)
        }
        fn bake(&mut self, _entry: &BakedLocalShadow, _indices: &mut Vec<usize>) -> Result<()> {
            Ok(())
        }
    }

    let (_, scene) = load_estate()?;
    let (mut device, mut context) = (None, None);
    // SAFETY: The requested feature-level slice and both output slots live through device creation.
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_WARP,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_FLAG(0),
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )?;
    }
    let mut writer = CountingWriter {
        device: device.unwrap(),
    };
    let mut bank = OmniShadowBank::new(create_black_cube_array_srv(&writer.device)?.0);
    let env = scene.env.evaluate_at(12.0, Vec3::ZERO);

    // Exercise both estate 34000003 bisectors:
    // 1) Hallway bisector near x ≈ -8.32 (L0 <-> L7),
    // 2) Greenhouse bisectors near x ≈ +0.25 and x ≈ -0.22 (L3 <-> L4 and L1 <-> L5).
    let trajectories: &[&[Vec3]] = &[
        &[
            Vec3::new(-7.6, 3.0, -4.3),
            Vec3::new(-8.17, 3.0, -4.3),
            Vec3::new(-8.37, 3.0, -4.3),
            Vec3::new(-8.9, 3.0, -4.3),
            Vec3::new(-9.4, 3.0, -4.3),
            Vec3::new(-8.8, 3.0, -4.3),
            Vec3::new(-7.6, 3.0, -4.3),
        ],
        &[
            Vec3::new(0.8, 0.7, 6.2),
            Vec3::new(0.32, 0.78, 5.8),
            Vec3::new(0.01, 0.87, 5.5),
            Vec3::new(-0.30, 0.95, 5.2),
            Vec3::new(-0.85, 1.05, 4.7),
            Vec3::new(-1.35, 1.15, 4.3),
            Vec3::new(0.8, 0.7, 6.2),
        ],
    ];

    let mut tier_swaps_seen = 0usize;
    for path in trajectories {
        // Cold-start at the beginning of each walk (simulating teleport/entry to the room).
        let mut prev_changes = ShadowChanges::default();
        bank.update(
            ShadowScene {
                lights: &scene.point_lights,
                changes: &prev_changes,
                env: &env,
                camera: path[0],
                show_furniture: true,
                hour: 12.0,
                dt: 1.0 / 60.0,
                synthetic: true,
            },
            &mut writer,
        )?;
        let mut prev_tier0 = bank.selected_tier0_lights();

        // Continuously moving caster inside the estate keeps caster_dirty slots active every frame.
        prev_changes.caster(
            None,
            Some((Vec3::new(-0.5, 1.0, -0.5), Vec3::new(0.5, 2.0, 0.5))),
            Some((Vec3::new(-0.4, 1.0, -0.4), Vec3::new(0.6, 2.0, 0.6))),
        );

        for &cam in &path[1..] {
            let prev_published: Vec<usize> = (0..scene.point_lights.len())
                .filter(|&id| bank.get_for_light(id).is_some())
                .collect();
            bank.update(
                ShadowScene {
                    lights: &scene.point_lights,
                    changes: &prev_changes,
                    env: &env,
                    camera: cam,
                    show_furniture: true,
                    hour: 12.0,
                    dt: 1.0 / 60.0,
                    synthetic: false,
                },
                &mut writer,
            )?;
            assert!(bank.last_bake_count() <= 2);

            let cur_tier0 = bank.selected_tier0_lights();
            if cur_tier0 != prev_tier0 {
                tier_swaps_seen += 1;
                prev_tier0 = cur_tier0;
            }

            // Every light that remained assigned and already owned a map must NEVER drop to None.
            for light_id in bank.selected_lights() {
                if prev_published.contains(&light_id) {
                    assert!(
                        bank.get_for_light(light_id).is_some(),
                        "light {light_id} dropped its shadow map during tier/caster update at {cam:?}"
                    );
                }
            }
        }
    }
    assert!(
        tier_swaps_seen >= 3,
        "expected >= 3 Tier-0 swaps across hallway + greenhouse bisectors, saw {tier_swaps_seen}"
    );
    Ok(())
}

#[test]
fn sqpack_projected_light_uses_the_retail_base_mip_sampler() -> Result<()> {
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT, D3D11_TEXTURE_ADDRESS_CLAMP,
    };

    let (mut assets, scene) = load_estate()?;
    let renderer = Renderer::new(None, 64, 64, &mut assets, &scene)?;
    let desc = renderer.projected_light_sampler_desc_for_test();
    assert_eq!(desc.Filter, D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT);
    assert_eq!(
        [desc.AddressU, desc.AddressV, desc.AddressW],
        [D3D11_TEXTURE_ADDRESS_CLAMP; 3]
    );
    assert_eq!((desc.MinLOD, desc.MaxLOD), (0.0, 0.0));
    Ok(())
}
