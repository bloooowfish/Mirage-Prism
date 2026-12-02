use glam::{Mat4, Vec3};

use crate::housing_live::{is_wall_or_floor_slot, wall_or_floor_category};
use crate::housing_scene::ids::{ExteriorFixtureKind, FixtureSlot, ObjectId, SceneOwner};
use crate::renderer::dynamic_scene::handles::{
    BatchKey, BatchMeta, DynamicHandleIndex, InstanceRef, OwnerGpuHandle,
};
use crate::renderer::omni_shadow::{CasterFilter, ShadowChanges};
use crate::renderer::types::BatchInstance;
use crate::scene::{LightFalloffType, OwnerTag, SceneLight, SceneLightShape};

fn sample_batch_instance(
    owner: SceneOwner,
    is_animated: bool,
    shadow_dynamic: bool,
) -> BatchInstance {
    BatchInstance {
        world: Mat4::IDENTITY,
        prev_world: Mat4::IDENTITY,
        root_world: Mat4::IDENTITY,
        stain_linear: [1.0; 3],
        is_furniture: true,
        receives_room_brightness: true,
        owner_furniture_id: Some(1),
        owner: owner.to_owner_tag(),
        is_chandelier: false,
        cast_dir_shadow: true,
        cast_omni_shadow: true,
        clip_distance: 0.0,
        emissive_enabled: true,
        base_emissive_enabled: true,
        object_behavior: None,
        shaft_light: None,
        obset_emissive_weight: 1.0,
        emissive_override: [0.0; 4],
        base_visible: true,
        editor_hidden: false,
        shadow_dynamic,
        visible: true,
        local_bounds: Some((Vec3::splat(-0.5), Vec3::splat(0.5))),
        aabb_min: Vec3::splat(-0.5),
        aabb_max: Vec3::splat(0.5),
        always_visible: false,
        is_animated,
        anim_list_slot: None,
        anim_seed: 0,
        anim_chain: Vec::new(),
    }
}

fn sample_point_light(pos: Vec3, range: f32, owner_furniture_id: Option<u32>) -> SceneLight {
    SceneLight {
        shape: SceneLightShape::Point,
        position: pos,
        direction: Vec3::NEG_Y,
        world: Mat4::from_translation(pos),
        root_world: Mat4::from_translation(pos),
        world_scale: 1.0,
        base_color_linear: [1.0; 3],
        color_linear: [1.0; 3],
        intensity: 1.0,
        falloff_type: LightFalloffType::Linear,
        range_rate: 1.0,
        effective_range: range,
        attenuation_scale: 1.0,
        spot_angle_deg: 0.0,
        spot_cone_falloff_deg: 0.0,
        flat_skew_rad: [0.0; 2],
        specular_enabled: true,
        bg_shadow_enabled: true,
        char_shadow_enabled: true,
        from_furniture: owner_furniture_id.is_some(),
        owner_furniture_id,
        owner: OwnerTag::WORLD,
        is_chandelier: false,
        base_visible: true,
        base_light_active: true,
        editor_hidden: false,
        visible: true,
        anim_seed: 0,
        anim_chain: Vec::new(),
        texture_path: None,
        follows_directional_light: false,
        ssao_omnishadows: true,
        shadow_plane_near: 0.1,
        plane_extents: [1.0, 1.0],
        clip_bounds: Default::default(),
    }
}

fn sample_batch_meta(mtrl: &str, mdl: &str, mesh_idx: usize) -> BatchMeta {
    BatchMeta {
        key: BatchKey {
            mtrl_path: mtrl.to_owned(),
            mdl_path: mdl.to_owned(),
            mesh_idx,
            enable_dither: false,
            movable: false,
        },
        is_bg_change_slot: false,
        default_mtrl_path: mtrl.to_owned(),
        texture_paths: Vec::new(),
    }
}

#[test]
fn handle_index_swap_remove_back_pointer_patch_and_batch_slot_reuse() {
    let mut index = DynamicHandleIndex::new(50.0);
    let (bi0, reused0) = index.alloc_batch_slot(sample_batch_meta("a.mtrl", "m.mdl", 0), 0);
    let (bi1, reused1) = index.alloc_batch_slot(sample_batch_meta("b.mtrl", "m.mdl", 1), 1);
    assert_eq!((bi0, reused0), (0, false));
    assert_eq!((bi1, reused1), (1, false));

    let owner_a = SceneOwner::Placed(ObjectId::new(10).unwrap()).to_owner_tag();
    let owner_b = SceneOwner::Placed(ObjectId::new(20).unwrap()).to_owner_tag();
    let owner_c = SceneOwner::Placed(ObjectId::new(30).unwrap()).to_owner_tag();

    for (owner, inst_idx) in [(owner_a, 0usize), (owner_b, 1), (owner_c, 2)] {
        let mut h = OwnerGpuHandle::new(Mat4::IDENTITY, Some(inst_idx as u32 + 1));
        h.instances.push(InstanceRef {
            batch_idx: bi0,
            inst_idx,
            local_in_owner: Mat4::IDENTITY,
            local_root_in_owner: Mat4::IDENTITY,
            default_stain_linear: [1.0; 3],
        });
        index.handles.insert(owner, h);
    }

    // Animated batch instances point to (batch 0, inst 1) and (batch 0, inst 2).
    let mut animated_batch_instances = vec![(bi0, 1usize), (bi0, 2usize)];

    // Simulate dense swap_remove(0) in batch 0: last element (inst_idx = 2, owner_c, anim_slot = 1)
    // moves into slot 0.
    index.handles.remove(&owner_a);
    index.patch_swapped_instance(bi0, 2, 0, owner_c, Some(1), &mut animated_batch_instances);

    assert_eq!(index.handles[&owner_c].instances[0].inst_idx, 0);
    assert_eq!(index.handles[&owner_b].instances[0].inst_idx, 1);
    assert_eq!(animated_batch_instances[0], (bi0, 1));
    assert_eq!(animated_batch_instances[1], (bi0, 0));

    // Releasing batch 0 keeps batch 1 stable and recycles slot 0 on the next allocation.
    index.release_batch_slot(bi0);
    assert!(index.batch_meta[bi0].is_none());
    assert!(index.batch_meta[bi1].is_some());
    assert_eq!(index.free_batch_slots, vec![bi0]);

    let (bi_recycled, reused_recycled) =
        index.alloc_batch_slot(sample_batch_meta("c.mtrl", "m2.mdl", 0), 2);
    assert_eq!((bi_recycled, reused_recycled), (0, true));
    assert!(index.batch_meta[bi1].is_some());
    assert!(index.free_batch_slots.is_empty());
}

#[test]
fn light_tombstone_and_free_list_recycle_preserves_indices() {
    let mut index = DynamicHandleIndex::new(50.0);
    let mut light_alive = Vec::new();

    assert_eq!(index.alloc_light_slot(&mut light_alive), (0, false));
    assert_eq!(index.alloc_light_slot(&mut light_alive), (1, false));
    assert_eq!(index.alloc_light_slot(&mut light_alive), (2, false));
    assert_eq!(light_alive, vec![true, true, true]);

    // Tombstone slot 1; double tombstone must be idempotent and never duplicate free-list entries.
    assert!(index.tombstone_light_slot(1, &mut light_alive));
    assert!(!index.tombstone_light_slot(1, &mut light_alive));
    assert!(!index.tombstone_light_slot(99, &mut light_alive));
    assert_eq!(light_alive, vec![true, false, true]);
    assert_eq!(index.free_light_slots, vec![1]);

    // Next allocation recycles tombstoned slot 1 without shifting slot 0 or slot 2.
    assert_eq!(index.alloc_light_slot(&mut light_alive), (1, true));
    assert_eq!(light_alive, vec![true, true, true]);
    assert!(index.free_light_slots.is_empty());

    // Subsequent allocation appends slot 3.
    assert_eq!(index.alloc_light_slot(&mut light_alive), (3, false));
    assert_eq!(light_alive, vec![true, true, true, true]);
}

#[test]
fn caster_filter_shadow_dynamic_promotion_and_demotion() {
    let owner = SceneOwner::Placed(ObjectId::new(1).unwrap());

    let mut static_chair = sample_batch_instance(owner, false, false);
    assert!(CasterFilter::All.matches_instance(&static_chair));
    assert!(CasterFilter::StaticOnly.matches_instance(&static_chair));
    assert!(!CasterFilter::DynamicOnly.matches_instance(&static_chair));

    // BeginDrag promotes static object into dynamic shadow casters.
    static_chair.shadow_dynamic = true;
    assert!(CasterFilter::All.matches_instance(&static_chair));
    assert!(!CasterFilter::StaticOnly.matches_instance(&static_chair));
    assert!(CasterFilter::DynamicOnly.matches_instance(&static_chair));

    // EndDrag demotes back into static base.
    static_chair.shadow_dynamic = false;
    assert!(CasterFilter::StaticOnly.matches_instance(&static_chair));
    assert!(!CasterFilter::DynamicOnly.matches_instance(&static_chair));

    // Inherently animated meshes remain DynamicOnly regardless of shadow_dynamic.
    let anim_fan = sample_batch_instance(owner, true, false);
    assert!(!CasterFilter::StaticOnly.matches_instance(&anim_fan));
    assert!(CasterFilter::DynamicOnly.matches_instance(&anim_fan));
}

#[test]
fn shadow_changes_retire_static_caster_respects_range_and_self_shadow() {
    let near_other_light = sample_point_light(Vec3::new(0.0, 2.0, 0.0), 6.0, Some(99));
    let own_lamp_light = sample_point_light(Vec3::new(0.0, 2.0, 0.0), 6.0, Some(42));
    let far_light = sample_point_light(Vec3::new(40.0, 2.0, 0.0), 6.0, Some(77));

    let mut changes = ShadowChanges::default();
    assert_eq!(changes.static_retire_count(), 0);

    let bounds = (Vec3::new(-1.0, 0.0, -1.0), Vec3::new(1.0, 2.0, 1.0));
    changes.retire_static_caster(Some(42), bounds);
    assert_eq!(changes.static_retire_count(), 1);

    assert!(
        changes.static_retire_affects(&near_other_light),
        "nearby light from a different owner must retire its static shadow base"
    );
    assert!(
        !changes.static_retire_affects(&own_lamp_light),
        "lamp's own geometry must remain self-shadow excluded"
    );
    assert!(
        !changes.static_retire_affects(&far_light),
        "out-of-range light must not retire its static shadow base"
    );

    changes.clear();
    assert_eq!(changes.static_retire_count(), 0);
    assert!(!changes.static_retire_affects(&near_other_light));
}

#[test]
fn fixture_slot_wall_and_floor_classification() {
    for (slot, cat) in [
        (FixtureSlot::GroundWalls, 9u8),
        (FixtureSlot::TopWalls, 9),
        (FixtureSlot::CellarWalls, 9),
        (FixtureSlot::GroundFloor, 10),
        (FixtureSlot::TopFloor, 10),
        (FixtureSlot::CellarFloor, 10),
    ] {
        assert!(is_wall_or_floor_slot(slot));
        assert_eq!(wall_or_floor_category(slot), Some(cat));
    }
    for non_mat_slot in [
        FixtureSlot::GroundChandelier,
        FixtureSlot::TopChandelier,
        FixtureSlot::CellarChandelier,
        FixtureSlot::GrandChandelier,
        FixtureSlot::InteriorWindow,
        FixtureSlot::InteriorDoor,
        FixtureSlot::Exterior(ExteriorFixtureKind::Roof),
    ] {
        assert!(!is_wall_or_floor_slot(non_mat_slot));
        assert_eq!(wall_or_floor_category(non_mat_slot), None);
    }
}

#[test]
fn missing_placeholder_handle_computes_bounds_and_box_pick_mesh_hits() {
    use crate::editor::picking::PickRay;
    use crate::housing_live::pick_cache::PickMeshCache;
    use crate::renderer::dynamic_scene::handles::recompute_handle_aabb;

    let world = Mat4::from_translation(Vec3::new(3.0, 1.5, -2.0)) * Mat4::from_rotation_y(0.75);
    let mut handle = OwnerGpuHandle::new(world, None);
    handle.placeholder_local_bounds = Some((
        crate::housing_scene::PLACEHOLDER_LOCAL_MIN,
        crate::housing_scene::PLACEHOLDER_LOCAL_MAX,
    ));
    recompute_handle_aabb(&mut handle, &[]);
    assert!(handle.has_valid_bounds());
    let (bmin, bmax) = handle.world_aabb;
    assert!(bmin.x < 3.0 && bmax.x > 3.0);
    assert!((bmin.y - 1.5).abs() < 1e-4);
    assert!(bmax.y > bmin.y + 0.6);

    let mut cache = PickMeshCache::new();
    let mesh_id_1 = cache.get_or_create_placeholder_box_mesh_id();
    let mesh_id_2 = cache.get_or_create_placeholder_box_mesh_id();
    assert_eq!(mesh_id_1, mesh_id_2);
    let mesh = cache
        .meshes()
        .get(&mesh_id_1)
        .expect("placeholder box mesh must be registered");

    let hit_ray = PickRay {
        origin: Vec3::new(0.0, 0.32, 2.0),
        dir: Vec3::NEG_Z,
    };
    let hit = mesh.ray_intersect(&hit_ray);
    assert!(hit.is_some(), "ray through center must hit placeholder box");

    let miss_ray = PickRay {
        origin: Vec3::new(2.0, 0.32, 2.0),
        dir: Vec3::NEG_Z,
    };
    assert!(
        mesh.ray_intersect(&miss_ray).is_none(),
        "ray outside bounds must miss placeholder box"
    );
}
