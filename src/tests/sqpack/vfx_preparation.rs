use super::{ALL_APRICOT_PATHS, LoadedApricotPackage};
use crate::assets::GameAssets;
use crate::renderer::gpu_cache::GpuCache;
use crate::renderer::gpu_context::GpuDeviceAndTargets;
use crate::renderer::vfx::{VfxLiveIo, VfxRenderer};
use crate::scene::{
    AnimChainStep, VfxInstance,
    ids::{ObjectId, SceneOwner},
};
use crate::tests::fixtures::game_dir;
use anyhow::Result;
use glam::{Mat4, Vec3};
use std::{collections::HashMap, sync::Arc};

const VALID: &str = "bgcommon/hou/common/vfx_hou_ind1/eff/igene_1078f1.avfx";
const EMPTY: &str = "vfx/common/eff/absent_stage3_test.avfx";

fn fixture(path: &str, owner: SceneOwner) -> VfxInstance {
    VfxInstance {
        asset_path: path.into(),
        world: Mat4::IDENTITY,
        root_world: Mat4::IDENTITY,
        position: Vec3::ZERO,
        tint: [1.0; 4],
        from_furniture: true,
        owner,
        is_chandelier: false,
        base_visible: false,
        base_vfx_active: true,
        visible: false,
        editor_hidden: false,
        anim_seed: 5,
        vfx_trigger: None,
        anim_chain: vec![AnimChainStep {
            base_pos: [0.0; 3],
            base_rot: [0.0; 3],
            base_scale: [1.0; 3],
            base_visible: true,
            tmfc_tracks: vec![],
            transform_ctrl: None,
            rotation_ctrl: None,
            clock_hand: None,
            color_ctrl: None,
            move_path: None,
            emissive: None,
            light_active: None,
            visibility: None,
            vfx_active: None,
        }],
    }
}

fn with_vfx(test: impl FnOnce(&mut VfxRenderer, &mut VfxLiveIo<'_>) -> Result<()>) -> Result<()> {
    assert!(
        game_dir().is_dir(),
        "Missing SqPack fixture: {}",
        game_dir().display()
    );
    let mut assets = GameAssets::open(game_dir())?;
    let graphics = GpuDeviceAndTargets::new(None, 64, 64)?;
    let mut gpu = GpuCache::new(&graphics.device)?;
    let mut vfx = VfxRenderer::new(&graphics.device, &mut assets, &mut gpu, &[], 64, 64)?;
    test(
        &mut vfx,
        &mut VfxLiveIo {
            device: &graphics.device,
            assets: &mut assets,
            gpu: &mut gpu,
        },
    )
}

fn add(
    vfx: &mut VfxRenderer,
    io: &mut VfxLiveIo<'_>,
    owner: SceneOwner,
    world: Mat4,
    instances: &[VfxInstance],
) -> Result<bool> {
    let prepared = vfx.prepare_instances(io, instances, vfx.next_seed_index())?;
    Ok(vfx.publish_owner_instances(owner, world, prepared))
}

fn replace(
    vfx: &mut VfxRenderer,
    io: &mut VfxLiveIo<'_>,
    instances: &[VfxInstance],
    roots: &HashMap<SceneOwner, Mat4>,
) -> Result<()> {
    let prepared = vfx.prepare_instances(io, instances, 0)?;
    vfx.publish_all_instances(prepared, roots);
    Ok(())
}

#[test]
fn stage3_sqpack_vfx_empty_siblings_keep_only_the_parent_with_a_future_emitter() -> Result<()> {
    with_vfx(|vfx, io| {
        let owner = SceneOwner::Placed(ObjectId::new(10).unwrap());
        let instances = [
            fixture(EMPTY, owner),
            fixture(VALID, owner),
            fixture(EMPTY, owner),
        ];
        let roots = HashMap::from([(owner, Mat4::IDENTITY)]);
        let initial = VfxRenderer::new(io.device, io.assets, io.gpu, &instances, 64, 64)?;
        let initial_count = initial.parent_anims.len();
        assert!(initial.emitter_count > 0);
        let mut added_counts = vec![];
        for _ in 0..2 {
            assert!(add(vfx, io, owner, Mat4::IDENTITY, &instances)?);
            added_counts.push(vfx.parent_anims.iter().filter(|p| p.alive).count());
            for emitter in &mut vfx.quad_emitters {
                emitter.pool.particles.clear();
            }
            assert!(!vfx.quad_emitters.is_empty());
            assert!(
                vfx.quad_emitters
                    .iter()
                    .all(|em| em.pool.particles.is_empty())
            );
            vfx.init_live_owner_index(&roots);
            assert!(vfx.has_owner(owner));
            let mut emitted = false;
            for em in &mut vfx.quad_emitters {
                for _ in 0..240 {
                    em.pool.step_one_tick(&em.desc);
                    emitted |= !em.pool.particles.is_empty();
                }
            }
            assert!(
                emitted,
                "the retained owner must support subsequent emission from an empty pool"
            );
            assert!(vfx.remove_owner(owner));
            assert!(vfx.parent_anims.iter().all(|p| !p.alive));
        }
        replace(vfx, io, &instances, &roots)?;
        let replaced = vfx.parent_anims.len();
        replace(vfx, io, &[fixture(EMPTY, owner)], &roots)?;
        assert_eq!(
            (
                initial_count,
                added_counts,
                replaced,
                vfx.parent_anims.len()
            ),
            (1, vec![1, 1], 1, 0)
        );
        Ok(())
    })
}

#[test]
fn stage3_sqpack_vfx_first_package_failure_preserves_draws_seed_and_is_retryable() -> Result<()> {
    with_vfx(|vfx, io| {
        let owner = SceneOwner::Placed(ObjectId::new(2).unwrap());
        let valid = fixture(VALID, owner);
        let real = vfx.native_apricot.fast.clone();
        vfx.native_apricot.fast = Arc::new(real.without_repositories_for_test());
        let before = (
            vfx.next_live_seed_idx,
            vfx.emitter_count,
            vfx.parent_anims.len(),
        );
        let attempt = add(vfx, io, owner, Mat4::IDENTITY, std::slice::from_ref(&valid));
        assert!(
            attempt.is_err(),
            "first-use shader package must fail during preparation"
        );
        assert_eq!(
            before,
            (
                vfx.next_live_seed_idx,
                vfx.emitter_count,
                vfx.parent_anims.len()
            )
        );
        assert!(!vfx.has_owner(owner));
        vfx.native_apricot.fast = real;
        assert!(add(vfx, io, owner, Mat4::IDENTITY, &[valid])?);
        assert_eq!(vfx.next_live_seed_idx, 1);
        Ok(())
    })
}

#[test]
fn stage3_sqpack_vfx_variant_failure_preserves_previous_scene_on_full_replace() -> Result<()> {
    with_vfx(|vfx, io| {
        let owner = SceneOwner::Placed(ObjectId::new(9).unwrap());
        let valid = fixture(VALID, owner);
        assert!(add(
            vfx,
            io,
            owner,
            Mat4::IDENTITY,
            std::slice::from_ref(&valid)
        )?);
        let before = (
            vfx.next_live_seed_idx,
            vfx.emitter_count,
            vfx.parent_anims.len(),
        );
        let next = SceneOwner::Placed(ObjectId::new(10).unwrap());
        // Retain valid retail packages and selectors but inject an invalid VS index at compilation.
        for (slot, path) in ALL_APRICOT_PATHS.into_iter().enumerate() {
            let mut package =
                LoadedApricotPackage::load_from_fast(io.device, &vfx.native_apricot.fast, path)?;
            assert!(package.pkg.hull_shaders.is_empty());
            std::mem::swap(
                &mut package.pkg.vertex_shaders,
                &mut package.pkg.hull_shaders,
            );
            package.vs_cache.clear();
            vfx.native_apricot.slots[slot] = Some(package);
        }
        let attempt = replace(
            vfx,
            io,
            &[fixture(VALID, next), fixture(VALID, next)],
            &HashMap::new(),
        );
        assert!(
            attempt.is_err(),
            "required variant must fail before replacing existing live owners"
        );
        assert_eq!(
            before,
            (
                vfx.next_live_seed_idx,
                vfx.emitter_count,
                vfx.parent_anims.len()
            )
        );
        assert!(vfx.has_owner(owner) && !vfx.has_owner(next));
        Ok(())
    })
}

#[test]
fn stage3_sqpack_vfx_six_missing_packages_report_errors_without_panicking() -> Result<()> {
    use super::ApricotShpkKind::*;
    with_vfx(|vfx, io| {
        let real = vfx.native_apricot.fast.clone();
        vfx.native_apricot.fast = Arc::new(real.without_repositories_for_test());
        let kinds = [Powder, Shape, Model, LightModel, Decal, GBufferDecal];
        for kind in kinds {
            assert!(vfx.native_apricot.package(kind).is_err());
            let err = vfx
                .native_apricot
                .package_mut(kind)
                .err()
                .expect("missing package");
            assert!(format!("{err:#}").contains(ALL_APRICOT_PATHS[super::kind_slot_index(kind)]));
        }
        vfx.native_apricot.fast = real;
        for kind in kinds {
            let (vs, ps) =
                vfx.native_apricot
                    .prepare_variant(io.device, kind, Default::default())?;
            let package = vfx.native_apricot.package(kind)?;
            assert!(package.compiled(vs, ps).is_ok());
            assert!(package.compiled(u32::MAX, ps).is_err());
            assert!(package.compiled(vs, u32::MAX).is_err());
        }
        Ok(())
    })
}

#[test]
fn stage3_sqpack_vfx_runtime_failure_is_reported_once_and_explicit_prepare_recovers() -> Result<()>
{
    use super::{ApricotSceneRequest, ApricotShpkKind::Model};
    with_vfx(|vfx, io| {
        let native = &mut vfx.native_apricot;
        let req = ApricotSceneRequest {
            point_light_count: 2,
            ..Default::default()
        };
        let package = native.package_mut(Model)?;
        std::mem::swap(
            &mut package.pkg.vertex_shaders,
            &mut package.pkg.hull_shaders,
        );
        package.vs_cache.clear();
        assert_eq!(native.variant_for_draw(io.device, Model, req), None);
        assert_eq!(native.runtime_failures.len(), 1);
        let package = native.package_mut(Model)?;
        assert!(package.selector_cache.contains_key(&req));
        std::mem::swap(
            &mut package.pkg.vertex_shaders,
            &mut package.pkg.hull_shaders,
        );
        assert_eq!(
            native.variant_for_draw(io.device, Model, req),
            None,
            "failed variant should not be retried every draw"
        );
        assert_eq!(native.runtime_failures.len(), 1);
        let base = ApricotSceneRequest::default();
        assert!(
            native.variant_for_draw(io.device, Model, base).is_some(),
            "unaffected variant still draws"
        );
        let recovered = native.prepare_variant(io.device, Model, req)?;
        assert!(native.runtime_failures.is_empty());
        assert_eq!(
            native.variant_for_draw(io.device, Model, req),
            Some(recovered)
        );
        Ok(())
    })
}

#[test]
fn stage3_sqpack_vfx_new_decal_package_and_two_staged_siblings_publish_in_order() -> Result<()> {
    use super::ApricotShpkKind;
    use crate::scene::{Scene, TableCustomOptions};
    with_vfx(|vfx, io| {
        let scene =
            Scene::build_table_only(io.assets, Some(1740), 0, &TableCustomOptions::default())?;
        assert!(!scene.vfx_instances.is_empty());
        let owner = SceneOwner::Placed(ObjectId::new(1).unwrap());
        let first = vfx.prepare_instances(io, &scene.vfx_instances, 0)?;
        assert!(vfx.native_apricot.package(ApricotShpkKind::Decal).is_ok());
        let next = first.next_seed_index();
        assert!(next > 0);
        let second = vfx.prepare_instances(io, &[fixture(VALID, owner)], next)?;
        let final_seed = second.next_seed_index();
        assert_eq!((vfx.next_seed_index(), vfx.emitter_count), (0, 0));
        assert!(vfx.publish_owner_instances(owner, Mat4::IDENTITY, first));
        assert_eq!(vfx.next_seed_index(), next);
        assert!(vfx.remove_owner(owner));
        assert!(vfx.publish_owner_instances(owner, Mat4::IDENTITY, second));
        assert_eq!(vfx.next_seed_index(), final_seed);
        assert!(vfx.has_owner(owner));
        let empty = vfx.prepare_instances(io, &[fixture(EMPTY, owner)], final_seed)?;
        assert_eq!(empty.next_seed_index(), final_seed);
        Ok(())
    })
}
