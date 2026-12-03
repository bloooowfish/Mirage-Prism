use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::Result;
use glam::{Mat4, Vec3};

use crate::assets::GameAssets;
use crate::db::{FurnitureObjectData, load_estate_full};
use crate::editor::delta::{ObjectBuildSpec, SceneDelta, ShellRebuildReason};
use crate::editor::document::{PresetId, Transform3D};
use crate::editor::picking::PickRay;
use crate::editor::repo::PresetRepository;
use crate::editor::scene_adapter::{SceneInput, preset_from_full_estate};
use crate::editor_overlay::{
    EditorOverlayFrame, EditorOverlayRenderer, GhostPreviewSpec, GhostVisualStatus,
    render_editor_overlay,
};
use crate::housing_live::HousingLiveRuntime;
use crate::housing_live::pick_cache::PICK_CACHE_MAX_BYTES;
use crate::housing_scene::ids::{FixtureSlot, HouseSize, ObjectId, SceneOwner, ZoneScope};
use crate::housing_scene::resolve_shell_territory;
use crate::renderer::camera::Camera;
use crate::renderer::{
    AtmosphereOptions, PostFxOptions, RenderOptions, Renderer, SceneFilterOptions,
};
use crate::scene::Scene;
use crate::tests::fixtures::{db_path, game_dir};
use crate::window::arbitration::EditTool;

const STRESS_ESTATE_ID: i64 = 34_000_003;
const STRESS_WIDTH: u32 = 256;
const STRESS_HEIGHT: u32 = 144;

pub(super) struct TempDir(PathBuf);

impl TempDir {
    pub(super) fn new(prefix: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = loop {
            let seq = NEXT.fetch_add(1, Ordering::Relaxed);
            let cand = std::env::temp_dir().join(format!(
                "mirage-prism-{prefix}-{}-{seq}",
                std::process::id()
            ));
            match fs::create_dir(&cand) {
                Ok(()) => break cand,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("create temp dir {}: {e}", cand.display()),
            }
        };
        Self(dir)
    }

    pub(super) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct ValidInteriorFixtures {
    walls: u32,
    floor: u32,
    chandelier: u32,
    window: u32,
    door: u32,
}

fn find_valid_interior_fixtures(
    assets: &mut GameAssets,
    input: &SceneInput,
) -> ValidInteriorFixtures {
    let housing =
        crate::housing_assets::HousingAssetTables::load(assets).expect("load housing asset tables");
    let find_mat = |cat: u8, avoid: u32| -> u32 {
        let mut ids: Vec<u32> = housing
            .interior_fixtures
            .iter()
            .filter(|&(&id, e)| {
                e.category == cat
                    && e.model_key > 0
                    && housing
                        .interior_fixture_mtrl(id, cat)
                        .is_some_and(|p| assets.exists(&p))
            })
            .map(|(&id, _)| id)
            .collect();
        ids.sort_unstable();
        ids.iter()
            .copied()
            .find(|&id| id != avoid)
            .or_else(|| ids.into_iter().next())
            .expect("expected valid wall/floor HousingInterior fixture")
    };
    let walls = find_mat(9, input.interior.ground_walls);
    let floor = find_mat(10, input.interior.ground_floor);

    let mut chand_ids: Vec<u32> = housing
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
    chand_ids.sort_unstable();
    let chandelier = chand_ids
        .iter()
        .copied()
        .find(|&id| id != input.interior.ground_chandelier)
        .or_else(|| chand_ids.into_iter().next())
        .expect("expected valid chandelier HousingInterior fixture");

    let mut ext_ids: Vec<(u32, u8)> = housing
        .exterior_fixtures
        .iter()
        .filter(|&(_, e)| e.category == 3 || e.category == 4)
        .map(|(&id, e)| (id, e.category))
        .collect();
    ext_ids.sort_unstable();

    let mut valid_windows = Vec::new();
    let mut valid_doors = Vec::new();
    for (id, cat) in ext_ids {
        if cat == 3 && housing.interior_window_sgb(assets, id).is_some() {
            valid_windows.push(id);
        } else if cat == 4 && housing.interior_door_sgb(assets, id).is_some() {
            valid_doors.push(id);
        }
    }
    let window = valid_windows
        .iter()
        .copied()
        .find(|&id| id != u32::from(input.interior.window_style))
        .or_else(|| valid_windows.into_iter().next())
        .expect("expected valid interior window fixture");
    let door = valid_doors
        .iter()
        .copied()
        .find(|&id| id != u32::from(input.interior.door_style))
        .or_else(|| valid_doors.into_iter().next())
        .expect("expected valid interior door fixture");

    ValidInteriorFixtures {
        walls,
        floor,
        chandelier,
        window,
        door,
    }
}

fn collect_churn_catalog_ids(assets: &GameAssets, input: &SceneInput, scene: &Scene) -> Vec<u16> {
    let housing =
        crate::housing_assets::HousingAssetTables::load(assets).expect("load housing asset tables");
    let id_to_cat: HashMap<ObjectId, u16> =
        input.objects.iter().map(|o| (o.id, o.catalog_id)).collect();
    let existing: HashSet<u16> = id_to_cat.values().copied().collect();
    let is_valid_furn = |cat_id: u16| -> bool {
        housing.furniture.get(&cat_id).is_some_and(|e| {
            e.employment_npc_list_id().is_none() && e.model_key > 0 && assets.exists(&e.sgb_path())
        })
    };

    let mut out = Vec::with_capacity(24);
    let mut seen = HashSet::new();
    let mut push_from_owners = |owners: Vec<SceneOwner>, cap: usize| {
        let mut added = 0usize;
        for owner in owners {
            if added >= cap {
                break;
            }
            if let SceneOwner::Placed(id) = owner
                && let Some(&cat) = id_to_cat.get(&id)
                && is_valid_furn(cat)
                && seen.insert(cat)
            {
                out.push(cat);
                added += 1;
            }
        }
    };

    // 1. Light-bearing mansion objects -> stresses free_light_slots + omni_shadows eviction.
    let light_owners: Vec<SceneOwner> = scene
        .point_lights
        .iter()
        .filter_map(|l| SceneOwner::from_owner_tag(l.owner))
        .collect();
    push_from_owners(light_owners, 5);

    // 2. VFX-bearing mansion objects -> stresses VfxRenderer tombstones & free_parent_anims.
    let vfx_owners: Vec<SceneOwner> = scene
        .vfx_instances
        .iter()
        .filter_map(|v| SceneOwner::from_owner_tag(v.owner))
        .collect();
    push_from_owners(vfx_owners, 5);

    // 3. Animated mansion objects -> stresses animated_batch_instances swap_remove back-pointers.
    let anim_owners: Vec<SceneOwner> = scene
        .draw_items
        .iter()
        .filter(|d| !d.anim_chain.is_empty() || d.object_behavior.is_some())
        .filter_map(|d| SceneOwner::from_owner_tag(d.owner))
        .collect();
    push_from_owners(anim_owners, 4);

    // 4. Fresh catalog IDs not in estate 34000003 -> stresses free_batch_slots + GpuCache loads.
    let mut fresh: Vec<(u16, u16)> = housing
        .furniture
        .iter()
        .filter(|&(&cat_id, e)| {
            !existing.contains(&cat_id)
                && e.employment_npc_list_id().is_none()
                && e.model_key > 0
                && assets.exists(&e.sgb_path())
        })
        .map(|(&cat_id, e)| (e.model_key, cat_id))
        .collect();
    fresh.sort_unstable();
    for &(_, cat_id) in &fresh {
        if out.len() >= 24 {
            break;
        }
        if seen.insert(cat_id) {
            out.push(cat_id);
        }
    }

    assert!(
        out.len() >= 20,
        "expected at least 20 valid furniture catalog IDs for churn, got {}",
        out.len()
    );
    out
}

fn build_edit_overlay(
    _camera: &Camera,
    selected: SceneOwner,
    hovered: Option<SceneOwner>,
    gizmo_pos: Vec3,
    _tool: EditTool,
    ghost_cat: Option<u16>,
) -> EditorOverlayFrame {
    EditorOverlayFrame {
        active: true,
        show_furniture: true,
        selected_owners: vec![selected],
        hovered_owner: hovered,
        error_owners: Vec::new(),
        grid_y: Some(0.0),
        grid_step: 0.25,
        ghosts: ghost_cat
            .into_iter()
            .map(|catalog_id| GhostPreviewSpec {
                catalog_id,
                scope: ZoneScope::Interior,
                world: Mat4::from_translation(gizmo_pos + Vec3::new(1.0, 0.0, 0.0)),
                status: GhostVisualStatus::Valid,
                overlay_existing: false,
            })
            .collect(),
        show_light_helpers: true,
        marquee_rect_px: Some(([16.0, 16.0], [160.0, 96.0])),
    }
}

struct StressGpu {
    renderer: Renderer,
    live: HousingLiveRuntime,
    overlay: Option<EditorOverlayRenderer>,
}

impl StressGpu {
    fn render_overlay(
        &mut self,
        assets: &mut GameAssets,
        camera: &Camera,
        frame: &EditorOverlayFrame,
    ) -> Result<()> {
        render_editor_overlay(
            &mut self.overlay,
            &mut self.renderer,
            self.live.housing_assets(),
            assets,
            camera,
            frame,
        )
    }
}

fn render_with_overlay_pair(
    gpu: &mut StressGpu,
    assets: &mut GameAssets,
    camera: &Camera,
    options: RenderOptions,
    edit_frame: &EditorOverlayFrame,
) -> Result<()> {
    gpu.renderer.render(camera, options)?;
    gpu.render_overlay(assets, camera, edit_frame)?;
    let view_frame = EditorOverlayFrame::default();
    assert!(!view_frame.active);
    gpu.renderer.render(camera, options)?;
    gpu.render_overlay(assets, camera, &view_frame)?;
    Ok(())
}

fn ray_aimed_at_owner(renderer: &Renderer, owner: SceneOwner) -> PickRay {
    let (bmin, bmax) = renderer
        .owner_world_aabb(owner.to_owner_tag())
        .expect("target placed object must have valid world AABB");
    let center = (bmin + bmax) * 0.5;
    let extent = (bmax - bmin).length().max(0.5);
    let origin = center + Vec3::new(0.0, extent * 1.1 + 1.0, extent * 1.4 + 1.2);
    PickRay {
        origin,
        dir: (center - origin).normalize(),
    }
}

fn run_drag_and_tier1_churn(
    gpu: &mut StressGpu,
    assets: &mut GameAssets,
    camera: &Camera,
    options: RenderOptions,
    target_id: ObjectId,
    hover_id: ObjectId,
    base_tf: Transform3D,
) -> Result<()> {
    let target_owner = SceneOwner::Placed(target_id);
    let hover_owner = SceneOwner::Placed(hover_id);

    // 15 cycles of BeginDrag -> 5x SetTransform -> EndDrag with Edit & View overlay renders.
    for cycle in 0..15u32 {
        gpu.live.apply_scene_deltas(
            &mut gpu.renderer,
            assets,
            &[SceneDelta::BeginDrag {
                scope: ZoneScope::Interior,
                ids: vec![target_id],
            }],
            None,
        )?;

        for step in 1..=5u32 {
            let offset = 0.08 * step as f32 + 0.02 * cycle as f32;
            let tf = Transform3D {
                pos: [
                    base_tf.pos[0] + offset,
                    base_tf.pos[1],
                    base_tf.pos[2] - offset * 0.5,
                ],
                rotation_rad: base_tf.rotation_rad + 0.05 * step as f32,
            };
            gpu.live.apply_scene_deltas(
                &mut gpu.renderer,
                assets,
                &[SceneDelta::SetTransform {
                    scope: ZoneScope::Interior,
                    id: target_id,
                    transform: tf,
                    teleport: false,
                }],
                None,
            )?;
            if step == 3 {
                let edit_frame = build_edit_overlay(
                    camera,
                    target_owner,
                    Some(hover_owner),
                    Vec3::from_array(tf.pos),
                    EditTool::Move,
                    None,
                );
                gpu.renderer.render(camera, options)?;
                gpu.render_overlay(assets, camera, &edit_frame)?;
            }
        }

        gpu.live.apply_scene_deltas(
            &mut gpu.renderer,
            assets,
            &[SceneDelta::EndDrag {
                scope: ZoneScope::Interior,
                ids: vec![target_id],
            }],
            None,
        )?;
        let tool = if cycle % 2 == 0 {
            EditTool::Move
        } else {
            EditTool::Rotate
        };
        let overlay = build_edit_overlay(
            camera,
            target_owner,
            Some(hover_owner),
            Vec3::from_array(base_tf.pos),
            tool,
            None,
        );
        if cycle % 3 == 0 {
            render_with_overlay_pair(gpu, assets, camera, options, &overlay)?;
        } else {
            gpu.renderer.render(camera, options)?;
            gpu.render_overlay(assets, camera, &overlay)?;
        }
    }

    // Restore original transform with teleport flag so object returns cleanly to mansion layout.
    gpu.live.apply_scene_deltas(
        &mut gpu.renderer,
        assets,
        &[SceneDelta::SetTransform {
            scope: ZoneScope::Interior,
            id: target_id,
            transform: base_tf,
            teleport: true,
        }],
        None,
    )?;

    verify_stain_and_visibility_churn(gpu, assets, camera, options, target_id)
}

fn verify_stain_and_visibility_churn(
    gpu: &mut StressGpu,
    assets: &mut GameAssets,
    camera: &Camera,
    options: RenderOptions,
    target_id: ObjectId,
) -> Result<()> {
    let target_owner = SceneOwner::Placed(target_id);
    let target_tag = target_owner.to_owner_tag();

    // Stain dye + undye (0) parity + SetHidden toggle + pick_ray visibility verification.
    let pre_count = gpu.renderer.owner_instance_count(target_tag);
    assert!(pre_count > 0);
    gpu.live.apply_scene_deltas(
        &mut gpu.renderer,
        assets,
        &[
            SceneDelta::SetStain {
                scope: ZoneScope::Interior,
                id: target_id,
                stain: 31,
            },
            SceneDelta::SetStain {
                scope: ZoneScope::Interior,
                id: target_id,
                stain: 85,
            },
        ],
        None,
    )?;
    gpu.renderer.render(camera, options)?;
    gpu.live.apply_scene_deltas(
        &mut gpu.renderer,
        assets,
        &[SceneDelta::SetStain {
            scope: ZoneScope::Interior,
            id: target_id,
            stain: 0,
        }],
        None,
    )?;
    gpu.renderer.render(camera, options)?;
    assert_eq!(gpu.renderer.owner_instance_count(target_tag), pre_count);

    let ray = ray_aimed_at_owner(&gpu.renderer, target_owner);
    let visible_hits = gpu.live.pick_ray(&gpu.renderer, assets, &ray, false);
    assert!(
        visible_hits.iter().any(|h| h.owner == target_owner),
        "visible placed object must be hit by pick_ray"
    );

    gpu.live.apply_scene_deltas(
        &mut gpu.renderer,
        assets,
        &[SceneDelta::SetHidden {
            scope: ZoneScope::Interior,
            id: target_id,
            hidden: true,
        }],
        None,
    )?;
    gpu.renderer.render(camera, options)?;
    let hidden_hits = gpu.live.pick_ray(&gpu.renderer, assets, &ray, false);
    assert!(
        hidden_hits.iter().all(|h| h.owner != target_owner),
        "hidden placed object must not be hit by pick_ray"
    );

    gpu.live.apply_scene_deltas(
        &mut gpu.renderer,
        assets,
        &[SceneDelta::SetHidden {
            scope: ZoneScope::Interior,
            id: target_id,
            hidden: false,
        }],
        None,
    )?;
    gpu.renderer.render(camera, options)?;
    let restored_hits = gpu.live.pick_ray(&gpu.renderer, assets, &ray, false);
    assert!(
        restored_hits.iter().any(|h| h.owner == target_owner),
        "unhidden placed object must be hit by pick_ray again"
    );
    Ok(())
}

fn run_tier2_add_replace_remove_churn(
    gpu: &mut StressGpu,
    assets: &mut GameAssets,
    camera: &Camera,
    options: RenderOptions,
    catalog_ids: &[u16],
    hover_id: ObjectId,
) -> Result<()> {
    let mut temp_ids = Vec::with_capacity(20);
    let mut verified_non_empty = 0usize;

    for cycle in 0..20usize {
        let temp_id = ObjectId::new(100_000 + cycle as u64).expect("non-zero ObjectId");
        let temp_owner = SceneOwner::Placed(temp_id);
        let temp_tag = temp_owner.to_owner_tag();
        let cat_a = catalog_ids[cycle % catalog_ids.len()];
        let cat_b = catalog_ids[(cycle + 1) % catalog_ids.len()];
        let pos = Vec3::new(
            ((cycle % 5) as f32 - 2.0) * 1.1,
            0.0,
            ((cycle / 5) as f32 - 2.0) * 1.1,
        );
        let base_spec = ObjectBuildSpec {
            id: temp_id,
            scope: ZoneScope::Interior,
            catalog_id: cat_a,
            world: Transform3D {
                pos: pos.to_array(),
                rotation_rad: (cycle as f32) * 0.25,
            }
            .to_mat4(),
            stain: 0,
            material_item_key: 0,
            object_data: FurnitureObjectData::default(),
            sgb_state: 0,
            hidden: false,
            vfx_disabled: false,
        };

        gpu.live.apply_scene_deltas(
            &mut gpu.renderer,
            assets,
            &[SceneDelta::AddObject(Box::new(base_spec.clone()))],
            None,
        )?;
        let added_count = gpu.renderer.owner_instance_count(temp_tag);
        if added_count > 0 {
            verified_non_empty += 1;
            let ray = ray_aimed_at_owner(&gpu.renderer, temp_owner);
            let _ = gpu.live.pick_ray(&gpu.renderer, assets, &ray, false);
            assert!(
                gpu.live.pick_cache_bytes() <= PICK_CACHE_MAX_BYTES,
                "PickMeshCache exceeded 16 MiB cap: {}",
                gpu.live.pick_cache_bytes()
            );
        }

        let edit_frame = build_edit_overlay(
            camera,
            temp_owner,
            Some(SceneOwner::Placed(hover_id)),
            pos,
            EditTool::Move,
            Some(cat_b),
        );
        gpu.renderer.render(camera, options)?;
        gpu.render_overlay(assets, camera, &edit_frame)?;

        // ReplaceObject toggling sgb_state (0 -> 1) + stain + alternate catalog model.
        let replace_spec = ObjectBuildSpec {
            catalog_id: cat_b,
            stain: 31,
            sgb_state: 1,
            ..base_spec
        };
        gpu.live.apply_scene_deltas(
            &mut gpu.renderer,
            assets,
            &[SceneDelta::ReplaceObject(Box::new(replace_spec))],
            None,
        )?;
        gpu.renderer.render(camera, options)?;

        // RemoveObject -> must release instances/lights/VFX tombstones with zero handle leak.
        gpu.live.apply_scene_deltas(
            &mut gpu.renderer,
            assets,
            &[SceneDelta::RemoveObject {
                scope: ZoneScope::Interior,
                id: temp_id,
            }],
            None,
        )?;
        assert_eq!(
            gpu.renderer.owner_instance_count(temp_tag),
            0,
            "removed temp object {temp_id:?} must have 0 instances"
        );
        assert!(
            gpu.renderer.owner_world_aabb(temp_tag).is_none(),
            "removed temp object {temp_id:?} must not leave a stale handle AABB"
        );
        if cycle % 4 == 0 {
            let view_frame = EditorOverlayFrame::default();
            gpu.renderer.render(camera, options)?;
            gpu.render_overlay(assets, camera, &view_frame)?;
        }
        temp_ids.push(temp_id);
    }

    assert!(
        verified_non_empty >= 16,
        "expected most churned catalog items to splice non-empty geometry, got {verified_non_empty}/20"
    );
    for temp_id in temp_ids {
        let tag = SceneOwner::Placed(temp_id).to_owner_tag();
        assert_eq!(gpu.renderer.owner_instance_count(tag), 0);
        assert!(gpu.renderer.owner_world_aabb(tag).is_none());
    }
    Ok(())
}

fn run_tier3_fixtures_and_renovation_rebuild(
    gpu: &mut StressGpu,
    assets: &mut GameAssets,
    camera: &Camera,
    options: RenderOptions,
    initial_input: &SceneInput,
    fixtures: &ValidInteriorFixtures,
    sample_id: ObjectId,
) -> Result<()> {
    // Tier 3 hot-swaps: GroundWalls, GroundFloor, GroundChandelier, InteriorWindow, InteriorDoor.
    gpu.live.apply_scene_deltas(
        &mut gpu.renderer,
        assets,
        &[
            SceneDelta::SetFixtureStyle {
                slot: FixtureSlot::GroundWalls,
                fixture_id: fixtures.walls,
                stain: 0,
            },
            SceneDelta::SetFixtureStyle {
                slot: FixtureSlot::GroundFloor,
                fixture_id: fixtures.floor,
                stain: 0,
            },
            SceneDelta::SetFixtureStyle {
                slot: FixtureSlot::GroundChandelier,
                fixture_id: fixtures.chandelier,
                stain: 0,
            },
            SceneDelta::SetFixtureStyle {
                slot: FixtureSlot::InteriorWindow,
                fixture_id: fixtures.window,
                stain: 31,
            },
            SceneDelta::SetFixtureStyle {
                slot: FixtureSlot::InteriorDoor,
                fixture_id: fixtures.door,
                stain: 31,
            },
            SceneDelta::SetFixtureStain {
                slot: FixtureSlot::InteriorWindow,
                stain: 0,
            },
            SceneDelta::SetFixtureStain {
                slot: FixtureSlot::InteriorDoor,
                stain: 0,
            },
        ],
        None,
    )?;
    let overlay = build_edit_overlay(
        camera,
        SceneOwner::Placed(sample_id),
        None,
        Vec3::ZERO,
        EditTool::Select,
        None,
    );
    render_with_overlay_pair(gpu, assets, camera, options, &overlay)?;

    // Tier 3 RebuildShell: switch renovation to a different Large interior territory, then restore.
    let alt_renovation = if initial_input.territory_id == 344 {
        18
    } else {
        6
    };
    let mut switched_input = initial_input.clone();
    switched_input.interior.renovation_row_id = alt_renovation;
    switched_input.territory_id = resolve_shell_territory(
        None,
        ZoneScope::Interior,
        HouseSize::Large,
        crate::housing_scene::ids::HousingDistrict::LavenderBeds,
        alt_renovation,
    );
    assert_ne!(switched_input.territory_id, initial_input.territory_id);

    let sample_tag = SceneOwner::Placed(sample_id).to_owner_tag();
    gpu.live.apply_scene_deltas(
        &mut gpu.renderer,
        assets,
        &[SceneDelta::RebuildShell {
            reason: ShellRebuildReason::RenovationChanged,
        }],
        Some(&switched_input),
    )?;
    render_with_overlay_pair(gpu, assets, camera, options, &overlay)?;
    assert!(
        gpu.renderer.owner_instance_count(sample_tag) > 0,
        "placed mansion object must survive renovation RebuildShell"
    );

    // Restore original mansion renovation shell.
    gpu.live.apply_scene_deltas(
        &mut gpu.renderer,
        assets,
        &[SceneDelta::RebuildShell {
            reason: ShellRebuildReason::RenovationChanged,
        }],
        Some(initial_input),
    )?;
    render_with_overlay_pair(gpu, assets, camera, options, &overlay)?;
    assert!(
        gpu.renderer.owner_instance_count(sample_tag) > 0,
        "placed mansion object must survive restore RebuildShell"
    );
    Ok(())
}

fn select_drag_targets(
    renderer: &Renderer,
    input: &SceneInput,
    scene: &Scene,
) -> (ObjectId, Transform3D, ObjectId) {
    let rich_owners: HashSet<SceneOwner> = scene
        .point_lights
        .iter()
        .filter_map(|l| SceneOwner::from_owner_tag(l.owner))
        .chain(
            scene
                .vfx_instances
                .iter()
                .filter_map(|v| SceneOwner::from_owner_tag(v.owner)),
        )
        .collect();
    let mut indexed_objs: Vec<(bool, ObjectId, Transform3D)> = input
        .objects
        .iter()
        .filter(|o| {
            let tag = SceneOwner::Placed(o.id).to_owner_tag();
            renderer.owner_instance_count(tag) > 0 && renderer.owner_world_aabb(tag).is_some()
        })
        .map(|o| {
            (
                rich_owners.contains(&SceneOwner::Placed(o.id)),
                o.id,
                o.transform,
            )
        })
        .collect();
    indexed_objs.sort_by_key(|(is_rich, _, _)| std::cmp::Reverse(*is_rich));
    assert!(
        indexed_objs.len() >= 2,
        "expected rendered furniture handles in 595-object mansion, got {}",
        indexed_objs.len()
    );
    let (_, target_id, target_tf) = indexed_objs.remove(0);
    let (_, hover_id, _) = indexed_objs.remove(0);
    (target_id, target_tf, hover_id)
}

#[test]
fn sqpack_m4_595_object_mansion_live_edit_stress_and_stability() -> Result<()> {
    let dir = game_dir();
    let db = db_path();
    assert!(
        dir.exists() && db.exists(),
        "Required fixture missing: {}, {}",
        dir.display(),
        db.display()
    );

    // 1. Load real 595-object estate 34000003 -> PresetDocument -> save/reload in RAII temp dir.
    let full = load_estate_full(db, STRESS_ESTATE_ID)?;
    let mut doc = preset_from_full_estate(
        &full,
        PresetId::new("m4-estate-34000003")?,
        Some("M4 Mansion 34000003".to_owned()),
        1_700_400_000,
    );
    assert_eq!(doc.shell.size, HouseSize::Large);
    assert!(
        doc.interior.furniture.len() >= 590,
        "expected ~595 indoor furnishings in estate 34000003, got {}",
        doc.interior.furniture.len()
    );

    let tmp = TempDir::new("m4-stress-repo");
    let mut repo = PresetRepository::open(tmp.path().join("presets"))?;
    let saved_path = repo.save(&mut doc, 1_700_400_010)?;
    assert_eq!(
        saved_path
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str()),
        Some("large"),
        "Large estate preset must persist under large/ subdir"
    );
    let reloaded = repo.load(&doc.meta.id)?;
    assert_eq!(reloaded, doc);

    // 2. Open GameAssets, drop redundant physis Excel reader, build 595-object scene + live Renderer.
    let mut assets = GameAssets::open(dir)?;
    assets.drop_excel_reader();

    let initial_input = SceneInput::from_preset(&reloaded);
    let scene = crate::housing_scene::build_from_input(&mut assets, &initial_input)?;
    let churn_catalogs = collect_churn_catalog_ids(&assets, &initial_input, &scene);
    let live = HousingLiveRuntime::new(&assets, &scene)?;
    let renderer =
        Renderer::new_interactive(None, STRESS_WIDTH, STRESS_HEIGHT, &mut assets, &scene)?;
    assert!(renderer.is_dynamic_scene_enabled());
    let mut gpu = StressGpu {
        renderer,
        live,
        overlay: None,
    };

    let (target_id, target_tf, hover_id) =
        select_drag_targets(&gpu.renderer, &initial_input, &scene);
    let options = RenderOptions {
        atmosphere: AtmosphereOptions {
            is_indoor: true,
            light_level: initial_input.light_level,
            ..Default::default()
        },
        postfx: PostFxOptions {
            enable_gtao: initial_input.enable_ssao,
            ..Default::default()
        },
        scene: SceneFilterOptions {
            enable_sgb_anim: true,
            ..Default::default()
        },
        ..RenderOptions::default()
    };
    let camera = Camera::look_at(Vec3::new(0.0, 3.2, 8.5), Vec3::new(0.0, 1.0, 0.0));
    gpu.renderer.render(&camera, options)?;

    // 3. Tier 1 drag/transform/stain/hidden churn + Edit/View overlay passes.
    run_drag_and_tier1_churn(
        &mut gpu,
        &mut assets,
        &camera,
        options,
        target_id,
        hover_id,
        target_tf,
    )?;

    // 4. Tier 2 Add/Replace(sgb_state)/Remove churn across 20 cycles (lights + VFX + anim + fresh).
    run_tier2_add_replace_remove_churn(
        &mut gpu,
        &mut assets,
        &camera,
        options,
        &churn_catalogs,
        hover_id,
    )?;

    // Exercise live overlay + target resize mid-session.
    gpu.renderer.resize(320, 180)?;
    let resize_overlay = build_edit_overlay(
        &camera,
        SceneOwner::Placed(target_id),
        Some(SceneOwner::Placed(hover_id)),
        Vec3::from_array(target_tf.pos),
        EditTool::Move,
        None,
    );
    render_with_overlay_pair(&mut gpu, &mut assets, &camera, options, &resize_overlay)?;
    gpu.renderer.resize(STRESS_WIDTH, STRESS_HEIGHT)?;

    // 5. Tier 3 all 5 interior fixture hot-swaps + renovation RebuildShell switch & restore.
    let valid_fixtures = find_valid_interior_fixtures(&mut assets, &initial_input);
    run_tier3_fixtures_and_renovation_rebuild(
        &mut gpu,
        &mut assets,
        &camera,
        options,
        &initial_input,
        &valid_fixtures,
        target_id,
    )?;

    // 6. Final pick_ray hit check + PickMeshCache cap + GPU synchronization.
    let final_ray = ray_aimed_at_owner(&gpu.renderer, SceneOwner::Placed(target_id));
    let final_hits = gpu
        .live
        .pick_ray(&gpu.renderer, &mut assets, &final_ray, false);
    assert!(
        final_hits
            .iter()
            .any(|h| h.owner == SceneOwner::Placed(target_id)),
        "final pick_ray must hit surviving mansion object after full stress suite; got {final_hits:?}"
    );
    assert!(
        gpu.live.pick_cache_bytes() > 0 && gpu.live.pick_cache_bytes() <= PICK_CACHE_MAX_BYTES,
        "PickMeshCache must remain populated within 16 MiB cap: {}",
        gpu.live.pick_cache_bytes()
    );
    gpu.renderer.finish_gpu()?;
    Ok(())
}
