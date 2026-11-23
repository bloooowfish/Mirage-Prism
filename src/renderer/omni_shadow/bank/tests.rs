use super::*;
use crate::assets::GameAssets;
use crate::renderer::{RenderOptions, Renderer, camera::Camera};
use crate::scene::{InteriorOverrides, Scene};
use std::path::{Path, PathBuf};

fn load_estate() -> Result<(GameAssets, Scene)> {
    let game = std::env::var_os("MIRAGE_GAME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(crate::cli::DEFAULT_GAME_DIR));
    let db = std::env::var_os("MIRAGE_DB_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(crate::cli::DEFAULT_DB_PATH));
    let mut assets = GameAssets::open(Path::new(&game))?;
    let scene = Scene::build_estate(
        &mut assets,
        Some(&db),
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

fn published(bank: &OmniShadowBank, lights: &[SceneLight], camera: Vec3, show: bool) {
    let expected = rank_visible_shadow_candidates(lights, camera, show);
    for (rank, &id) in expected.iter().enumerate() {
        let e = bank
            .get_for_light(id)
            .expect("ranked light must own a completed map");
        assert_eq!(e.light_idx, id);
        assert_eq!(e.owner_furniture_id, lights[id].owner_furniture_id);
        assert_eq!(e.tier0_slot, (rank < 4).then_some(rank));
        let spec = TargetSpec::for_light(&lights[id], e.tier0_slot);
        assert_eq!(TargetSpec(e.kind, e.resolution[0] as u32), spec);
    }
    for id in 0..lights.len() {
        if !expected.contains(&id) && expected.len() == MAX_OMNI_SHADOWS {
            assert!(bank.get_for_light(id).is_none());
        }
    }
}

#[test]
fn graphics_estate_shadows_drain_and_stay_idle_for_120_frames() -> Result<()> {
    let (mut assets, scene) = load_estate()?;
    let mut renderer = Renderer::new(None, 192, 128, &mut assets, &scene)?;
    let mut options = RenderOptions {
        enable_sgb_anim: false,
        is_indoor: scene.env.is_indoor_housing,
        eorzea_hour: 16.5,
        ..RenderOptions::default()
    };
    let mut camera = Camera::look_at(CAMERAS[0], CAMERAS[1]);
    renderer.render(&camera, options)?;
    published(
        &renderer.omni_shadows,
        &renderer.scene_gpu.scene_lights,
        camera.pos,
        true,
    );
    assert!(
        renderer
            .omni_shadows
            .slots
            .iter()
            .filter_map(|s| s.ready.as_ref())
            .all(|e| e.fade == 0.0)
    );
    for e in renderer
        .omni_shadows
        .slots
        .iter()
        .filter_map(|s| s.ready.as_ref())
        .filter(|e| e.kind == BakedShadowKind::Plane)
    {
        let env = scene.env.evaluate_at(options.eorzea_hour, camera.pos);
        let expected = compute_plane_skew(&renderer.scene_gpu.scene_lights[e.light_idx], &env).1;
        assert!(expected.abs_diff_eq(e.light_dir, 1e-5));
    }
    camera.pos = CAMERAS[1];
    let mut baked = 0;
    for _ in 0..MAX_OMNI_SHADOWS {
        renderer.render(&camera, options)?;
        assert!(renderer.omni_shadows.last_bake_count <= 2);
        baked += renderer.omni_shadows.last_bake_count;
        if renderer.omni_shadows.refresh.next().is_none() {
            break;
        }
    }
    assert!(baked > 0, "camera movement must replace at least one map");
    published(
        &renderer.omni_shadows,
        &renderer.scene_gpu.scene_lights,
        camera.pos,
        true,
    );
    // Advance two actual SGB poses before restoring the static pose and the interactive budget.
    options.enable_sgb_anim = true;
    for t in [2.0, 3.0] {
        renderer.set_synthetic_elapsed(Some(t));
        renderer.render(&camera, options)?;
    }
    options.enable_sgb_anim = false;
    renderer.set_synthetic_elapsed(None);
    for _ in 0..MAX_OMNI_SHADOWS {
        renderer.render(&camera, options)?;
        assert!(renderer.omni_shadows.last_bake_count <= 2);
        if renderer.omni_shadows.refresh.next().is_none() {
            break;
        }
    }
    assert!(renderer.omni_shadows.refresh.next().is_none());
    for _ in 0..120 {
        renderer.render(&camera, options)?;
        assert_eq!(renderer.omni_shadows.last_bake_count, 0);
    }
    renderer.set_synthetic_elapsed(Some(3.0));
    camera.pos = CAMERAS[0];
    renderer.render(&camera, options)?;
    assert!(renderer.omni_shadows.refresh.next().is_none());
    published(
        &renderer.omni_shadows,
        &renderer.scene_gpu.scene_lights,
        camera.pos,
        true,
    );
    options.show_furniture = false;
    renderer.render(&camera, options)?;
    published(
        &renderer.omni_shadows,
        &renderer.scene_gpu.scene_lights,
        camera.pos,
        false,
    );
    for (id, l) in renderer
        .scene_gpu
        .scene_lights
        .iter()
        .enumerate()
        .filter(|(_, l)| l.from_furniture)
    {
        assert!(
            renderer.omni_shadows.get_for_light(id).is_none(),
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
fn sqpack_projected_light_uses_the_retail_base_mip_sampler() -> Result<()> {
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT, D3D11_SAMPLER_DESC, D3D11_TEXTURE_ADDRESS_CLAMP,
    };

    let (mut assets, scene) = load_estate()?;
    let renderer = Renderer::new(None, 64, 64, &mut assets, &scene)?;
    let mut desc = D3D11_SAMPLER_DESC::default();
    // SAFETY: The live device sampler writes its descriptor into our local value.
    unsafe { renderer.states.projected_light_sampler.GetDesc(&mut desc) };
    assert_eq!(desc.Filter, D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT);
    assert_eq!(
        [desc.AddressU, desc.AddressV, desc.AddressW],
        [D3D11_TEXTURE_ADDRESS_CLAMP; 3]
    );
    assert_eq!((desc.MinLOD, desc.MaxLOD), (0.0, 0.0));
    Ok(())
}
