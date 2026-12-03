use std::fs::File;
use std::path::Path;
use std::time::Instant;

use glam::{Mat4, Vec3};

use crate::assets::GameAssets;
use crate::assets::light_clip::LightClipBounds;
use crate::db::{EmploymentNpcVariant, FurnitureObjectData};
use crate::editor::delta::{ObjectBuildSpec, SceneDelta};
use crate::editor::document::{PlacedObject, PresetDocument, Transform3D};
use crate::editor::picking::PickRay;
use crate::editor::scene_adapter::SceneInput;
use crate::editor_overlay::{
    EditorOverlayFrame, EditorOverlayRenderer, GhostPreviewSpec, GhostVisualStatus,
    render_editor_overlay,
};
use crate::housing_live::HousingLiveRuntime;
use crate::housing_scene::ids::{HouseSize, ObjectId, SceneOwner, ZoneScope};
use crate::renderer::camera::Camera;
use crate::renderer::{PostFxOptions, RenderOptions, Renderer, SceneFilterOptions, ShadowOptions};
use crate::scene::character::ghost_mesh::bake_character_ghost_mesh;
use crate::scene::{LightFalloffType, OwnerTag, SceneLight, SceneLightShape};
use crate::tests::fixtures::game_dir;

const FRAME_W: u32 = 768;
const FRAME_H: u32 = 432;

fn m4_render_options() -> RenderOptions {
    RenderOptions {
        postfx: PostFxOptions {
            enable_taa: false,
            enable_auto_exposure: false,
            enable_dof: false,
            enable_bloom: false,
            enable_godrays: false,
            enable_motion_blur: false,
            enable_vignette: false,
            exposure: 1.0,
            ..Default::default()
        },
        shadow: ShadowOptions {
            enabled: true,
            omni_enabled: true,
            ..Default::default()
        },
        scene: SceneFilterOptions {
            enable_sgb_anim: true,
            sgb_anim_speed: 1.0,
            ..Default::default()
        },
        ..RenderOptions::default()
    }
}

fn make_fill_light(pos: Vec3, intensity: f32, range: f32) -> SceneLight {
    let world = Mat4::from_translation(pos);
    SceneLight {
        shape: SceneLightShape::Point,
        position: pos,
        direction: Vec3::NEG_Y,
        world,
        root_world: world,
        world_scale: 1.0,
        base_color_linear: [3.6, 3.1, 2.5],
        color_linear: [3.6, 3.1, 2.5],
        intensity,
        falloff_type: LightFalloffType::Quadratic,
        range_rate: 1.0,
        effective_range: range,
        attenuation_scale: 1.0,
        spot_angle_deg: 0.0,
        spot_cone_falloff_deg: 0.0,
        flat_skew_rad: [0.0, 0.0],
        specular_enabled: true,
        bg_shadow_enabled: true,
        char_shadow_enabled: true,
        from_furniture: true,
        owner: OwnerTag::WORLD,
        owner_furniture_id: None,
        is_chandelier: false,
        base_visible: true,
        base_light_active: true,
        visible: true,
        editor_hidden: false,
        anim_seed: 0,
        anim_chain: Vec::new(),
        texture_path: None,
        follows_directional_light: false,
        ssao_omnishadows: false,
        shadow_plane_near: 0.1,
        plane_extents: [0.0, 0.0],
        clip_bounds: LightClipBounds::default(),
    }
}

fn placed_permit(
    id: ObjectId,
    catalog_id: u16,
    pos: [f32; 3],
    variant: Option<EmploymentNpcVariant>,
) -> PlacedObject {
    PlacedObject {
        id,
        catalog_id,
        transform: Transform3D {
            pos,
            rotation_rad: 0.0,
        },
        object_data: FurnitureObjectData {
            npc_variant: variant,
            ..FurnitureObjectData::default()
        },
        ..PlacedObject::default()
    }
}

fn read_png_rgba(path: &Path) -> Vec<u8> {
    let file = File::open(path).expect("open saved m4 png");
    let decoder = png::Decoder::new(std::io::BufReader::new(file));
    let mut reader = decoder.read_info().expect("read png header");
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).expect("decode png frame");
    assert_eq!((info.width, info.height), (FRAME_W, FRAME_H));
    buf.truncate(info.buffer_size());
    buf
}

fn render_and_save(
    renderer: &mut Renderer,
    camera: &Camera,
    options: RenderOptions,
    png_path: &Path,
) -> Vec<u8> {
    renderer.render(camera, options).expect("render m4 frame");
    renderer.finish_gpu().expect("finish_gpu");
    crate::screenshot::save_renderer_png(renderer, png_path).expect("save m4 png");
    read_png_rgba(png_path)
}

fn count_diff_pixels(a: &[u8], b: &[u8], x_range: std::ops::Range<usize>, threshold: i32) -> usize {
    let w = FRAME_W as usize;
    let mut changed = 0usize;
    for y in 0..(FRAME_H as usize) {
        for x in x_range.clone() {
            let o = (y * w + x) * 4;
            let diff = (i32::from(a[o]) - i32::from(b[o])).abs()
                + (i32::from(a[o + 1]) - i32::from(b[o + 1])).abs()
                + (i32::from(a[o + 2]) - i32::from(b[o + 2])).abs();
            if diff >= threshold {
                changed += 1;
            }
        }
    }
    changed
}

struct M4Gpu {
    renderer: Renderer,
    live: HousingLiveRuntime,
    overlay: Option<EditorOverlayRenderer>,
}

fn verify_picking_and_marquee(
    gpu: &mut M4Gpu,
    assets: &mut GameAssets,
    camera: &Camera,
    ids: &[ObjectId],
) {
    for &id in ids {
        let owner = SceneOwner::Placed(id);
        let (bmin, bmax) = gpu
            .renderer
            .owner_world_aabb(owner.to_owner_tag())
            .expect("NPC has valid world_aabb");
        assert!(bmin.is_finite() && bmax.is_finite() && bmax.y > bmin.y + 0.25);
        let center = (bmin + bmax) * 0.5;
        let ray = PickRay {
            origin: Vec3::new(center.x, center.y, center.z + 3.5),
            dir: Vec3::NEG_Z,
        };
        let pick = gpu
            .live
            .pick_viewport_ray(&gpu.renderer, assets, &ray, true);
        assert_eq!(
            pick.placed_hits.first().map(|h| h.owner),
            Some(owner),
            "pick_viewport_ray must hit NPC {id:?} at center {center:?}"
        );
        let hidden_pick = gpu
            .live
            .pick_viewport_ray(&gpu.renderer, assets, &ray, false);
        assert!(
            hidden_pick.placed_hits.is_empty(),
            "show_furniture=false must skip NPC picking"
        );
    }

    let aspect = (FRAME_W as f32) / (FRAME_H as f32);
    let vp = camera.projection_matrix(aspect) * camera.view_matrix();
    let selected = gpu.live.marquee_select(
        &mut gpu.renderer,
        vp,
        [0.0, 0.0],
        [FRAME_W as f32, FRAME_H as f32],
        [FRAME_W as f32, FRAME_H as f32],
        true,
    );
    for &id in ids {
        assert!(
            selected.contains(&id),
            "marquee_select must include NPC {id:?}; got {selected:?}"
        );
    }
}

fn verify_tier1_transform_and_hidden(
    gpu: &mut M4Gpu,
    assets: &mut GameAssets,
    id: ObjectId,
    orig_pos: [f32; 3],
) {
    let owner = SceneOwner::Placed(id);
    let tag = owner.to_owner_tag();
    let moved_pos = [orig_pos[0] + 0.15, orig_pos[1] + 0.25, orig_pos[2] + 0.90];
    let delta_move = SceneDelta::SetTransform {
        scope: ZoneScope::Interior,
        id,
        transform: Transform3D {
            pos: moved_pos,
            rotation_rad: 0.35,
        },
        teleport: true,
    };
    let t0 = Instant::now();
    gpu.live
        .apply_scene_deltas(&mut gpu.renderer, assets, &[delta_move], None)
        .expect("Tier-1 SetTransform on NPC");
    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    assert!(
        elapsed_ms < 5.0,
        "Tier-1 NPC SetTransform took {elapsed_ms:.3}ms (budget < 5ms)"
    );

    let (bmin, bmax) = gpu
        .renderer
        .owner_world_aabb(tag)
        .expect("moved NPC bounds");
    let center = (bmin + bmax) * 0.5;
    assert!(
        (center.z - moved_pos[2]).abs() < 0.35 && (bmin.y - moved_pos[1]).abs() < 0.5,
        "moved NPC world_aabb {bmin:?}..{bmax:?} did not follow {moved_pos:?}"
    );
    let ray_new = PickRay {
        origin: Vec3::new(center.x, center.y, center.z + 2.5),
        dir: Vec3::NEG_Z,
    };
    let pick_new = gpu
        .live
        .pick_viewport_ray(&gpu.renderer, assets, &ray_new, true);
    assert_eq!(
        pick_new.placed_hits.first().map(|h| h.owner),
        Some(owner),
        "NPC must be pickable at moved world transform"
    );

    // Tier-1 SetHidden hides NPC from picking, then unhiding restores it.
    gpu.live
        .apply_scene_deltas(
            &mut gpu.renderer,
            assets,
            &[SceneDelta::SetHidden {
                scope: ZoneScope::Interior,
                id,
                hidden: true,
            }],
            None,
        )
        .expect("Tier-1 SetHidden(true)");
    let pick_hidden = gpu
        .live
        .pick_viewport_ray(&gpu.renderer, assets, &ray_new, true);
    assert!(
        !pick_hidden.placed_hits.iter().any(|h| h.owner == owner),
        "hidden NPC must not be pickable"
    );

    gpu.live
        .apply_scene_deltas(
            &mut gpu.renderer,
            assets,
            &[
                SceneDelta::SetHidden {
                    scope: ZoneScope::Interior,
                    id,
                    hidden: false,
                },
                SceneDelta::SetTransform {
                    scope: ZoneScope::Interior,
                    id,
                    transform: Transform3D {
                        pos: orig_pos,
                        rotation_rad: 0.0,
                    },
                    teleport: true,
                },
            ],
            None,
        )
        .expect("restore NPC visibility and position");
}

fn verify_ghost_and_collision_radius(
    gpu: &mut M4Gpu,
    assets: &mut GameAssets,
    camera: &Camera,
    options: RenderOptions,
    mat_spec: &CharacterSpawnSpecAlias,
) {
    if gpu.overlay.is_none() {
        let (device, _, _, width, height) = gpu.renderer.present_ui_targets();
        gpu.overlay = Some(
            EditorOverlayRenderer::new(device, width, height)
                .expect("create overlay renderer for M4 ghost test"),
        );
    }
    let (verts, indices) = gpu
        .overlay
        .as_mut()
        .expect("overlay initialized")
        .inspect_ghost_baked_mesh_counts(
            &mut gpu.renderer,
            gpu.live.housing_assets(),
            assets,
            ZoneScope::Interior,
            243,
        )
        .expect("ghost mesh inspection")
        .expect("cat=243 permit must produce a baked ghost mesh");
    assert!(
        verts > 100 && indices > 300 && indices.is_multiple_of(3),
        "unexpected ghost mesh counts for cat=243: verts={verts}, indices={indices}"
    );

    let radius = gpu.live.resolve_catalog_collision_radius(
        &mut gpu.renderer,
        assets,
        ZoneScope::Interior,
        243,
    );
    let expected = bake_character_ghost_mesh(assets, &mat_spec.appearance)
        .expect("bake cat=243 ghost mesh")
        .bounds
        .xz_footprint_radius();
    assert!(
        (radius - expected).abs() < 1e-4 && (0.15..=2.50).contains(&radius),
        "cat=243 collision radius {radius} != expected xz_footprint_radius {expected}"
    );

    // Exercise live D3D11 GhostPass rendering for an employment NPC permit.
    let overlay = EditorOverlayFrame {
        active: true,
        ghosts: vec![GhostPreviewSpec {
            catalog_id: 243,
            scope: ZoneScope::Interior,
            world: Mat4::from_translation(Vec3::new(0.0, 0.0, 1.0)),
            status: GhostVisualStatus::Valid,
            overlay_existing: false,
        }],
        ..EditorOverlayFrame::default()
    };
    gpu.renderer
        .render(camera, options)
        .expect("render frame before NPC placement ghost");
    render_editor_overlay(
        &mut gpu.overlay,
        &mut gpu.renderer,
        gpu.live.housing_assets(),
        assets,
        camera,
        &overlay,
    )
    .expect("render NPC placement ghost overlay");
    gpu.renderer.finish_gpu().expect("finish_gpu after ghost");
}

type CharacterSpawnSpecAlias = crate::scene::character::CharacterSpawnSpec;

fn verify_variant_swap(
    gpu: &mut M4Gpu,
    assets: &mut GameAssets,
    camera: &Camera,
    options: RenderOptions,
    out_dir: &Path,
    img_before: &[u8],
    all_ids: [ObjectId; 5],
) {
    let [id_mat, id_namazu, ..] = all_ids;
    let bg_batch_sig_before = gpu.renderer.bg_batch_instance_counts();
    let swap_deltas = vec![
        SceneDelta::ReplaceObject(Box::new(ObjectBuildSpec {
            id: id_mat,
            scope: ZoneScope::Interior,
            catalog_id: 243,
            world: Mat4::from_translation(Vec3::new(-2.0, 0.0, 0.0)),
            stain: 0,
            material_item_key: 0,
            object_data: FurnitureObjectData {
                npc_variant: Some(EmploymentNpcVariant {
                    race_id: 5,
                    gender: 1,
                    enpc_base_id: 0,
                }),
                ..FurnitureObjectData::default()
            },
            sgb_state: 0,
            hidden: false,
            vfx_disabled: false,
        })),
        SceneDelta::ReplaceObject(Box::new(ObjectBuildSpec {
            id: id_namazu,
            scope: ZoneScope::Interior,
            catalog_id: 768,
            world: Mat4::from_translation(Vec3::new(-1.0, 0.0, 0.0)),
            stain: 0,
            material_item_key: 0,
            object_data: FurnitureObjectData {
                npc_variant: Some(EmploymentNpcVariant {
                    race_id: 10,
                    gender: 0,
                    enpc_base_id: 0,
                }),
                ..FurnitureObjectData::default()
            },
            sgb_state: 0,
            hidden: false,
            vfx_disabled: false,
        })),
    ];
    gpu.live
        .apply_scene_deltas(&mut gpu.renderer, assets, &swap_deltas, None)
        .expect("Tier-2 NPC variant ReplaceObject");
    assert_eq!(gpu.renderer.character_count(), 5);
    assert_eq!(
        bg_batch_sig_before,
        gpu.renderer.bg_batch_instance_counts(),
        "NPC ReplaceObject must cause 0 BG batch rebuilds"
    );

    let img_after = render_and_save(
        &mut gpu.renderer,
        camera,
        options,
        &out_dir.join("m4_after_variant_swap.png"),
    );
    assert!(gpu.renderer.has_chara_stencil());
    let total_diff = count_diff_pixels(img_before, &img_after, 0..(FRAME_W as usize), 15);
    let left_half_diff = count_diff_pixels(img_before, &img_after, 0..((FRAME_W / 2) as usize), 15);
    assert!(
        total_diff >= 400 && left_half_diff >= 400,
        "variant swap must visibly change Material Supplier + Namazu (total={total_diff}, left={left_half_diff})"
    );
}

#[test]
fn character_m4_employment_npcs_end_to_end() {
    let mut assets = GameAssets::open(game_dir()).expect("open retail SqPack");
    let out_dir = std::env::temp_dir().join("mirage_prism_m4");
    std::fs::create_dir_all(&out_dir).expect("create temp m4 dir");

    let mut doc = PresetDocument::default();
    doc.shell.size = HouseSize::Small;
    doc.shell.territory_override = Some(282);

    let id_mat = doc.allocate_object_id();
    let id_namazu = doc.allocate_object_id();
    let id_lop = doc.allocate_object_id();
    let id_felyne = doc.allocate_object_id();
    let id_node = doc.allocate_object_id();
    let all_ids = [id_mat, id_namazu, id_lop, id_felyne, id_node];

    doc.interior.furniture.push(placed_permit(
        id_mat,
        243,
        [-2.0, 0.0, 0.0],
        Some(EmploymentNpcVariant {
            race_id: 0,
            gender: 0,
            enpc_base_id: 0,
        }),
    ));
    doc.interior.furniture.push(placed_permit(
        id_namazu,
        768,
        [-1.0, 0.0, 0.0],
        Some(EmploymentNpcVariant {
            race_id: 9,
            gender: 0,
            enpc_base_id: 0,
        }),
    ));
    doc.interior
        .furniture
        .push(placed_permit(id_lop, 1374, [0.0, 0.0, 0.0], None));
    doc.interior
        .furniture
        .push(placed_permit(id_felyne, 1684, [1.0, 0.0, 0.0], None));
    doc.interior
        .furniture
        .push(placed_permit(id_node, 733, [2.0, 0.0, 0.0], None));

    let input = SceneInput::from_preset(&doc);
    let mut scene =
        crate::housing_scene::build_from_input(&mut assets, &input).expect("build M4 scene");
    assert_eq!(scene.characters.len(), 5, "all 5 permits must spawn NPCs");
    for &id in &all_ids {
        assert!(
            !scene
                .draw_items
                .iter()
                .any(|d| d.owner == SceneOwner::Placed(id).to_owner_tag()),
            "permit proxy SGB for {id:?} must stay suppressed"
        );
    }
    let mat_spec_initial = scene.characters[0].clone();
    scene
        .point_lights
        .push(make_fill_light(Vec3::new(0.2, 2.25, 2.5), 3.2, 10.0));

    let live = HousingLiveRuntime::new(&assets, &scene).expect("HousingLiveRuntime (M4)");
    let renderer = Renderer::new_interactive(None, FRAME_W, FRAME_H, &mut assets, &scene)
        .expect("Renderer::new_interactive (M4)");
    assert_eq!(renderer.character_count(), 5);
    let mut gpu = M4Gpu {
        renderer,
        live,
        overlay: None,
    };

    let options = m4_render_options();
    let camera = Camera::look_at(Vec3::new(0.0, 1.45, 4.35), Vec3::new(0.0, 0.85, 0.0));
    gpu.renderer.set_synthetic_elapsed(Some(0.25));

    // 1. Render initial 5-NPC room lineup.
    let img_before = render_and_save(
        &mut gpu.renderer,
        &camera,
        options,
        &out_dir.join("m4_employment_npcs_room.png"),
    );
    assert!(
        gpu.renderer.has_chara_stencil(),
        "5 visible NPCs must set has_chara_stencil"
    );

    // 2. Verify 3D picking & marquee selection across all 5 NPCs.
    verify_picking_and_marquee(&mut gpu, &mut assets, &camera, &all_ids);

    // 3. Verify Tier-1 SetTransform (<5ms) + SetHidden on Allagan Resupply Node.
    verify_tier1_transform_and_hidden(&mut gpu, &mut assets, id_node, [2.0, 0.0, 0.0]);

    // 4. Verify Tier-2 ReplaceObject variant swaps (Material Supplier Hyur M -> Au Ra F;
    //    Namazu Regular -> Festive) with ZERO BG batch rebuilds.
    verify_variant_swap(
        &mut gpu,
        &mut assets,
        &camera,
        options,
        &out_dir,
        &img_before,
        all_ids,
    );

    // 5. Verify baked placement ghost mesh + collision radius for cat=243.
    verify_ghost_and_collision_radius(&mut gpu, &mut assets, &camera, options, &mat_spec_initial);

    // 6. Remove all 5 NPCs via SceneDelta::RemoveObject and assert stencil clears.
    let remove_deltas: Vec<SceneDelta> = all_ids
        .iter()
        .map(|&id| SceneDelta::RemoveObject {
            scope: ZoneScope::Interior,
            id,
        })
        .collect();
    gpu.live
        .apply_scene_deltas(&mut gpu.renderer, &mut assets, &remove_deltas, None)
        .expect("RemoveObject all 5 NPCs");
    assert_eq!(gpu.renderer.character_count(), 0);
    gpu.renderer
        .render(&camera, options)
        .expect("render after removing all NPCs");
    gpu.renderer.finish_gpu().expect("finish_gpu after remove");
    assert!(
        !gpu.renderer.has_chara_stencil(),
        "removing all NPCs must clear has_chara_stencil"
    );
}
