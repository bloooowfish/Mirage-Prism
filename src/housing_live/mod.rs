pub(crate) mod pick_cache;

use std::collections::HashMap;

use anyhow::Result;
use glam::{Mat4, Vec3};

use crate::assets::GameAssets;
use crate::editor::delta::{ObjectBuildSpec, SceneDelta};
use crate::editor::document::AtmosphereSettings;
use crate::editor::picking::{
    FastRay, PickHit, PickInstance, PickRay, ViewportPickResult, marquee_select,
    pick_viewport_sorted, surface_raycast,
};
use crate::editor::scene_adapter::SceneInput;
use crate::editor::shell_collision::{
    DEFAULT_ITEM_COLLISION_RADIUS, compute_item_collision_radius,
};
use crate::housing_assets::HousingAssetTables;
use crate::housing_live::pick_cache::PickMeshCache;
use crate::housing_scene::ids::{FixtureSlot, ObjectId, SceneOwner, ZoneScope};
use crate::housing_scene::{self, FixtureMount, FixtureMountRequest, fixture_mounts};
use crate::renderer::Renderer;
use crate::renderer::dynamic_scene::{
    DynamicSceneTransaction, OwnerPatchPrepareSpec, PreparedMaterialSwap, PreparedOwnerPatch,
};
use crate::scene::collision::ShellCollisionData;
use crate::scene::{OwnerTag, Scene};

/// Returns whether a `FixtureSlot` represents an interior wall/floor material override slot.
pub(crate) const fn is_wall_or_floor_slot(slot: FixtureSlot) -> bool {
    matches!(
        slot,
        FixtureSlot::GroundWalls
            | FixtureSlot::GroundFloor
            | FixtureSlot::TopWalls
            | FixtureSlot::TopFloor
            | FixtureSlot::CellarWalls
            | FixtureSlot::CellarFloor
    )
}

/// Returns the `HousingInterior` category ID (`9` = walls, `10` = floor) for wall/floor slots.
pub(crate) const fn wall_or_floor_category(slot: FixtureSlot) -> Option<u8> {
    match slot {
        FixtureSlot::GroundWalls | FixtureSlot::TopWalls | FixtureSlot::CellarWalls => Some(9),
        FixtureSlot::GroundFloor | FixtureSlot::TopFloor | FixtureSlot::CellarFloor => Some(10),
        _ => None,
    }
}

const CATALOG_RADIUS_CACHE_CAP: usize = 2048;

/// App-side housing orchestrator for live scene edits, CPU ray picking, collision-radius
/// resolution, fixture mounts, and pending atmosphere updates.
pub struct HousingLiveRuntime {
    pub(crate) housing_assets: HousingAssetTables,
    pub(crate) pick_cache: PickMeshCache,
    pick_candidates_scratch: Vec<PickInstance>,
    pub(crate) catalog_radius_cache: HashMap<(ZoneScope, u16), (f32, u64)>,
    catalog_radius_clock: u64,
    pub(crate) fixture_mounts: Vec<FixtureMount>,
    pub(crate) shell_collision: ShellCollisionData,
    pub(crate) active_scope: ZoneScope,
    pub(crate) pending_atmosphere: Option<AtmosphereSettings>,
}

enum PreparedHousingDelta<'a> {
    Simple(&'a SceneDelta),
    Patch {
        patch: Box<PreparedOwnerPatch>,
        shell_collision: Option<(OwnerTag, ShellCollisionData)>,
    },
    Material(PreparedMaterialSwap),
}

fn safe_inverse(m: Mat4) -> Mat4 {
    if m.determinant().abs() > 1e-8 {
        m.inverse()
    } else {
        Mat4::IDENTITY
    }
}

#[derive(Clone, Copy)]
enum PickFilter {
    Ray(FastRay),
    Aabb { min: Vec3, max: Vec3 },
}

impl PickFilter {
    fn matches(self, bmin: Vec3, bmax: Vec3) -> bool {
        match self {
            Self::Ray(fast) => fast.ray_aabb(bmin, bmax).is_some(),
            Self::Aabb { min, max } => {
                bmin.x <= max.x
                    && bmax.x >= min.x
                    && bmin.y <= max.y
                    && bmax.y >= min.y
                    && bmin.z <= max.z
                    && bmax.z >= min.z
            }
        }
    }
}

fn delta_invalidates_depth(delta: &SceneDelta) -> bool {
    matches!(
        delta,
        SceneDelta::AddObject(_)
            | SceneDelta::ReplaceObject(_)
            | SceneDelta::RemoveObject { .. }
            | SceneDelta::SetTransform { .. }
            | SceneDelta::SetHidden { .. }
            | SceneDelta::SetFixtureStyle { .. }
            | SceneDelta::RebuildShell { .. }
    )
}

fn merge_character_pick_hits(
    renderer: &Renderer,
    ray: &PickRay,
    max_t: Option<f32>,
    hits: &mut Vec<PickHit>,
) {
    let char_hits = renderer.raycast_characters(ray.origin, ray.dir);
    if char_hits.is_empty() {
        return;
    }
    let mut changed = false;
    for ch in char_hits {
        if let Some(limit) = max_t
            && ch.distance > limit
        {
            continue;
        }
        let Some(owner) = SceneOwner::from_owner_tag(OwnerTag(ch.user_tag)) else {
            continue;
        };
        let pick_hit = PickHit {
            owner,
            t: ch.distance,
            world_pos: ch.world_pos,
            world_normal: ch.world_normal,
        };
        if let Some(existing) = hits.iter_mut().find(|h| h.owner == owner) {
            if pick_hit.t < existing.t {
                *existing = pick_hit;
                changed = true;
            }
        } else {
            hits.push(pick_hit);
            changed = true;
        }
    }
    if changed {
        hits.sort_by(|a, b| a.t.total_cmp(&b.t));
    }
}

impl HousingLiveRuntime {
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "convenience constructor used by live-edit tests and harnesses"
        )
    )]
    pub fn new(assets: &GameAssets, scene: &Scene) -> Result<Self> {
        let housing_assets = HousingAssetTables::load(assets)?;
        let mut rt = Self::from_tables_and_mounts(housing_assets, fixture_mounts(scene));
        rt.shell_collision = scene.shell_collision.clone();
        Ok(rt)
    }

    pub fn from_tables_and_mounts(
        housing_assets: HousingAssetTables,
        fixture_mounts: Vec<FixtureMount>,
    ) -> Self {
        Self {
            housing_assets,
            pick_cache: PickMeshCache::new(),
            pick_candidates_scratch: Vec::new(),
            catalog_radius_cache: HashMap::new(),
            catalog_radius_clock: 0,
            fixture_mounts,
            shell_collision: ShellCollisionData::default(),
            active_scope: ZoneScope::Interior,
            pending_atmosphere: None,
        }
    }

    pub fn shell_collision(&self) -> &ShellCollisionData {
        &self.shell_collision
    }

    pub fn set_shell_collision(&mut self, shell_collision: ShellCollisionData) {
        self.shell_collision = shell_collision;
    }

    pub fn set_fixture_mounts(&mut self, mounts: Vec<FixtureMount>) {
        self.fixture_mounts = mounts;
    }

    pub fn sync_from_scene(&mut self, scene: &Scene) {
        self.fixture_mounts = fixture_mounts(scene);
        self.shell_collision = scene.shell_collision.clone();
    }

    pub fn housing_assets(&self) -> &HousingAssetTables {
        &self.housing_assets
    }

    #[cfg(test)]
    pub fn housing_assets_mut(&mut self) -> &mut HousingAssetTables {
        &mut self.housing_assets
    }

    #[cfg(test)]
    pub fn pick_cache_bytes(&self) -> usize {
        self.pick_cache.total_bytes()
    }

    pub fn take_pending_atmosphere(&mut self) -> Option<AtmosphereSettings> {
        self.pending_atmosphere.take()
    }

    pub fn cached_catalog_collision_radius(
        &self,
        scope: ZoneScope,
        catalog_id: u16,
    ) -> Option<f32> {
        self.catalog_radius_cache
            .get(&(scope, catalog_id))
            .map(|&(r, _)| r)
    }

    pub fn resolve_catalog_collision_radius(
        &mut self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        scope: ZoneScope,
        catalog_id: u16,
    ) -> f32 {
        let key = (scope, catalog_id);
        if let Some(&(r, _)) = self.catalog_radius_cache.get(&key) {
            self.catalog_radius_clock = self.catalog_radius_clock.wrapping_add(1);
            let tick = self.catalog_radius_clock;
            if let Some(entry) = self.catalog_radius_cache.get_mut(&key) {
                entry.1 = tick;
            }
            return r;
        }
        let Some((light_clips, mdl_meta_cache)) = renderer.dynamic_scene_caches_mut() else {
            return DEFAULT_ITEM_COLLISION_RADIUS;
        };
        let is_employment_permit = scope == ZoneScope::Interior
            && self
                .housing_assets
                .furniture
                .get(&catalog_id)
                .is_some_and(|entry| entry.employment_npc_list_id().is_some());
        let retail_r = if is_employment_permit {
            None
        } else {
            housing_scene::resolve_retail_collision_radius(
                assets,
                &self.housing_assets,
                mdl_meta_cache,
                scope,
                catalog_id,
            )
        };
        let r = if let Some(retail_r) = retail_r {
            retail_r
        } else {
            let synth_id = ObjectId::new(1).expect("non-zero synthetic id");
            let spec = ObjectBuildSpec {
                id: synth_id,
                scope,
                catalog_id,
                world: Mat4::IDENTITY,
                stain: 0,
                material_item_key: 0,
                object_data: crate::db::FurnitureObjectData::default(),
                sgb_state: 0,
                hidden: false,
                vfx_disabled: false,
            };
            housing_scene::build_single_object(
                assets,
                &self.housing_assets,
                light_clips,
                mdl_meta_cache,
                SceneOwner::Placed(synth_id),
                &spec,
            )
            .ok()
            .and_then(|built| {
                if let Some(chara) = built.character {
                    crate::scene::character::ghost_mesh::bake_character_ghost_mesh(
                        assets,
                        &chara.appearance,
                    )
                    .ok()
                    .map(|baked| baked.bounds.xz_footprint_radius())
                } else {
                    Some(compute_item_collision_radius(
                        built.bounds_min,
                        built.bounds_max,
                    ))
                }
            })
            .unwrap_or(DEFAULT_ITEM_COLLISION_RADIUS)
        };
        if self.catalog_radius_cache.len() >= CATALOG_RADIUS_CACHE_CAP
            && !self.catalog_radius_cache.contains_key(&key)
            && let Some(&oldest_key) = self
                .catalog_radius_cache
                .iter()
                .min_by_key(|&(_, &(_, tick))| tick)
                .map(|(k, _)| k)
        {
            self.catalog_radius_cache.remove(&oldest_key);
        }
        self.catalog_radius_clock = self.catalog_radius_clock.wrapping_add(1);
        self.catalog_radius_cache
            .insert(key, (r, self.catalog_radius_clock));
        r
    }

    pub fn rebuild_shell(
        &mut self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        input: &SceneInput,
    ) -> Result<()> {
        if !renderer.is_dynamic_scene_enabled() {
            return Ok(());
        }
        let mut meta_cache = renderer.take_mdl_meta_cache();
        let scene = match housing_scene::build_from_input_with_caches(
            assets,
            &self.housing_assets,
            input,
            Some(&mut meta_cache),
        ) {
            Ok(scene) => scene,
            Err(err) => {
                renderer.restore_mdl_meta_cache(meta_cache);
                return renderer.finish_dynamic_edit(assets, Err(err));
            }
        };
        let rebuilt_mounts = fixture_mounts(&scene);
        let rebuilt_collision = scene.shell_collision.clone();
        renderer.replace_scene(assets, scene)?;
        self.fixture_mounts = rebuilt_mounts;
        self.shell_collision = rebuilt_collision;
        self.active_scope = input.scope;
        Ok(())
    }

    pub fn apply_scene_deltas(
        &mut self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        deltas: &[SceneDelta],
        rebuild_input: Option<&SceneInput>,
    ) -> Result<()> {
        if !renderer.is_dynamic_scene_enabled() || deltas.is_empty() {
            return Ok(());
        }
        if deltas.iter().any(delta_invalidates_depth) {
            renderer.invalidate_depth_history();
        }
        if deltas
            .iter()
            .any(|delta| matches!(delta, SceneDelta::RebuildShell { .. }))
        {
            let input = rebuild_input.ok_or_else(|| {
                anyhow::anyhow!("a shell rebuild requires the proposed scene input")
            })?;
            return self.rebuild_shell(renderer, assets, input);
        }
        let structural = deltas.iter().any(|delta| {
            matches!(
                delta,
                SceneDelta::AddObject(_)
                    | SceneDelta::ReplaceObject(_)
                    | SceneDelta::SetFixtureStyle { .. }
            )
        });
        if !structural {
            renderer.check_dynamic_device_status()?;
            #[cfg(test)]
            for i in 1..=deltas.len() {
                crate::renderer::dynamic_scene::test_failures::check(
                    crate::renderer::dynamic_scene::test_failures::FailurePoint::Delta(i),
                )?;
            }
            self.publish_simple_deltas_batched(renderer, assets, deltas);
            return Ok(());
        }
        let result = self.prepare_and_publish(renderer, assets, deltas);
        renderer.finish_dynamic_edit(assets, result)
    }

    fn prepare_and_publish(
        &mut self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        deltas: &[SceneDelta],
    ) -> Result<()> {
        let mut tx = renderer.begin_dynamic_transaction();
        let mut prepared = Vec::with_capacity(deltas.len());
        for delta in deltas {
            #[cfg(test)]
            crate::renderer::dynamic_scene::test_failures::check(
                crate::renderer::dynamic_scene::test_failures::FailurePoint::Delta(
                    prepared.len() + 1,
                ),
            )?;
            prepared.push(match delta {
                SceneDelta::AddObject(spec) | SceneDelta::ReplaceObject(spec) => {
                    PreparedHousingDelta::Patch {
                        patch: Box::new(
                            self.prepare_placed_object(renderer, assets, &mut tx, spec)?,
                        ),
                        shell_collision: None,
                    }
                }
                SceneDelta::SetFixtureStyle {
                    slot,
                    fixture_id,
                    stain,
                } => self.prepare_fixture_style(
                    renderer,
                    assets,
                    &mut tx,
                    *slot,
                    *fixture_id,
                    *stain,
                )?,
                other => PreparedHousingDelta::Simple(other),
            });
        }
        renderer.check_dynamic_device_status()?;
        for delta in prepared {
            match delta {
                PreparedHousingDelta::Simple(delta) => {
                    self.publish_simple_delta(renderer, assets, delta);
                }
                PreparedHousingDelta::Patch {
                    patch,
                    shell_collision,
                } => {
                    if let Some((owner, sc)) = shell_collision {
                        self.shell_collision.replace_owner(owner, &sc);
                    }
                    tx.publish_owner_patch(renderer, *patch);
                }
                PreparedHousingDelta::Material(swap) => {
                    tx.publish_owner_material_swap(renderer, swap);
                }
            }
        }
        tx.finish_commit(renderer, assets);
        Ok(())
    }

    fn prepare_placed_object(
        &self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        tx: &mut DynamicSceneTransaction,
        spec: &ObjectBuildSpec,
    ) -> Result<PreparedOwnerPatch> {
        let owner = SceneOwner::Placed(spec.id);
        let (light_clips, mdl_meta_cache) = renderer
            .dynamic_scene_caches_mut()
            .expect("dynamic scene enabled");
        let built = housing_scene::build_single_object(
            assets,
            &self.housing_assets,
            light_clips,
            mdl_meta_cache,
            owner,
            spec,
        )?;
        tx.prepare_owner_patch(
            renderer,
            assets,
            OwnerPatchPrepareSpec {
                owner: owner.to_owner_tag(),
                world: spec.world,
                built,
                hidden: spec.hidden,
                vfx_disabled: spec.vfx_disabled,
                alloc_synth_owner_id: true,
            },
        )
    }

    fn prepare_fixture_style<'a>(
        &self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        tx: &mut DynamicSceneTransaction,
        slot: FixtureSlot,
        fixture_id: u32,
        stain: u8,
    ) -> Result<PreparedHousingDelta<'a>> {
        let owner = SceneOwner::Fixture(slot).to_owner_tag();
        if is_wall_or_floor_slot(slot) {
            let override_mtrl = if fixture_id == 0 {
                None
            } else {
                Some(
                    wall_or_floor_category(slot)
                        .and_then(|category| {
                            self.housing_assets
                                .interior_fixture_mtrl(fixture_id, category)
                        })
                        .ok_or_else(|| {
                            anyhow::anyhow!("No material for {slot:?} fixture {fixture_id}")
                        })?,
                )
            };
            let swap = tx.prepare_owner_material_swap(renderer, assets, owner, override_mtrl)?;
            return Ok(PreparedHousingDelta::Material(swap));
        }
        let (light_clips, mdl_meta_cache) = renderer
            .dynamic_scene_caches_mut()
            .expect("dynamic scene enabled");
        let mut built = housing_scene::build_fixture_mounts(
            assets,
            &self.housing_assets,
            light_clips,
            mdl_meta_cache,
            FixtureMountRequest {
                slot,
                fixture_id,
                stain,
                mounts: &self.fixture_mounts,
            },
        )?;
        let shell_collision = std::mem::take(&mut built.shell_collision);
        let patch = tx.prepare_owner_patch(
            renderer,
            assets,
            OwnerPatchPrepareSpec {
                owner,
                world: Mat4::IDENTITY,
                built,
                hidden: false,
                vfx_disabled: false,
                alloc_synth_owner_id: false,
            },
        )?;
        Ok(PreparedHousingDelta::Patch {
            patch: Box::new(patch),
            shell_collision: Some((owner, shell_collision)),
        })
    }

    fn publish_simple_deltas_batched(
        &mut self,
        renderer: &mut Renderer,
        assets: &GameAssets,
        deltas: &[SceneDelta],
    ) {
        let mut removed = Vec::new();
        let mut transforms = Vec::new();
        for delta in deltas {
            match delta {
                SceneDelta::SetTransform {
                    id,
                    transform,
                    teleport,
                    ..
                } => {
                    if !removed.is_empty() {
                        renderer.remove_owners_batch(&removed);
                        removed.clear();
                    }
                    transforms.push((
                        SceneOwner::Placed(*id).to_owner_tag(),
                        transform.to_mat4(),
                        *teleport,
                    ));
                }
                SceneDelta::RemoveObject { id, .. } => {
                    if !transforms.is_empty() {
                        renderer.set_owner_transforms_batch(&transforms);
                        transforms.clear();
                    }
                    removed.push(SceneOwner::Placed(*id).to_owner_tag());
                }
                _ => {
                    if !transforms.is_empty() {
                        renderer.set_owner_transforms_batch(&transforms);
                        transforms.clear();
                    }
                    if !removed.is_empty() {
                        renderer.remove_owners_batch(&removed);
                        removed.clear();
                    }
                    self.publish_simple_delta(renderer, assets, delta);
                }
            }
        }
        if !transforms.is_empty() {
            renderer.set_owner_transforms_batch(&transforms);
        }
        if !removed.is_empty() {
            renderer.remove_owners_batch(&removed);
        }
    }

    fn publish_simple_delta(
        &mut self,
        renderer: &mut Renderer,
        assets: &GameAssets,
        delta: &SceneDelta,
    ) {
        match delta {
            SceneDelta::BeginDrag { ids, .. } => {
                let tags: Vec<OwnerTag> = ids
                    .iter()
                    .map(|&id| SceneOwner::Placed(id).to_owner_tag())
                    .collect();
                renderer.begin_drag_owners(&tags);
            }
            SceneDelta::EndDrag { ids, .. } => {
                let tags: Vec<OwnerTag> = ids
                    .iter()
                    .map(|&id| SceneOwner::Placed(id).to_owner_tag())
                    .collect();
                renderer.end_drag_owners(&tags);
            }
            SceneDelta::SetTransform {
                id,
                transform,
                teleport,
                ..
            } => renderer.set_owner_transform(
                SceneOwner::Placed(*id).to_owner_tag(),
                transform.to_mat4(),
                *teleport,
            ),
            SceneDelta::SetHidden { id, hidden, .. } => {
                renderer.set_owner_hidden(SceneOwner::Placed(*id).to_owner_tag(), *hidden);
            }
            SceneDelta::SetVfxDisabled {
                id, vfx_disabled, ..
            } => {
                renderer
                    .set_owner_vfx_disabled(SceneOwner::Placed(*id).to_owner_tag(), *vfx_disabled);
            }
            SceneDelta::SetStain { id, stain, .. } => {
                renderer.set_owner_stain(assets, SceneOwner::Placed(*id).to_owner_tag(), *stain);
            }
            SceneDelta::SetFixtureStain { slot, stain } => {
                renderer.set_owner_stain(assets, SceneOwner::Fixture(*slot).to_owner_tag(), *stain);
            }
            SceneDelta::UpdateAtmosphere(atmo) => {
                if let Some(wid) = atmo.weather_id {
                    renderer.sync_active_weather(wid);
                }
                self.pending_atmosphere = Some(*atmo);
            }
            SceneDelta::RemoveObject { id, .. } => {
                renderer.remove_owner(SceneOwner::Placed(*id).to_owner_tag());
            }
            SceneDelta::AddObject(_)
            | SceneDelta::ReplaceObject(_)
            | SceneDelta::SetFixtureStyle { .. }
            | SceneDelta::RebuildShell { .. } => {
                unreachable!("structural deltas are published through their prepared resources")
            }
        }
    }

    fn collect_pick_candidates_into(
        &mut self,
        renderer: &Renderer,
        assets: &mut GameAssets,
        filter: PickFilter,
        include_shell: bool,
        show_furniture: bool,
        out: &mut Vec<PickInstance>,
    ) {
        out.clear();
        renderer.collect_pickable_batch_instances(
            |tag| {
                let owner = SceneOwner::from_owner_tag(tag).unwrap_or(SceneOwner::Shell);
                let is_placed = matches!(owner, SceneOwner::Placed(_));
                !((is_placed && !show_furniture) || (!is_placed && !include_shell))
            },
            |bmin, bmax| filter.matches(bmin, bmax),
            |inst| {
                let owner = SceneOwner::from_owner_tag(inst.owner).unwrap_or(SceneOwner::Shell);
                let is_placed = matches!(owner, SceneOwner::Placed(_));
                let Some(mesh_id) =
                    self.pick_cache
                        .get_or_load_mesh_id(assets, inst.mdl_path, inst.mesh_idx)
                else {
                    return;
                };
                out.push(PickInstance {
                    owner,
                    world: inst.world,
                    inv_world: inst.inv_world,
                    world_aabb: (inst.aabb_min, inst.aabb_max),
                    mesh_id,
                    pickable: true,
                    two_sided: is_placed || inst.two_sided,
                    occludes_placed: !is_placed && inst.batch_occludes,
                });
            },
        );
        if show_furniture {
            let mut placeholders = Vec::new();
            renderer.for_each_placeholder_owner(|tag, world, aabb| {
                if let Some(owner) = SceneOwner::from_owner_tag(tag)
                    && filter.matches(aabb.0, aabb.1)
                {
                    placeholders.push((owner, world, aabb));
                }
            });
            if !placeholders.is_empty() {
                let placeholder_mesh_id = self.pick_cache.get_or_create_placeholder_box_mesh_id();
                for (owner, world, world_aabb) in placeholders {
                    out.push(PickInstance {
                        owner,
                        world,
                        inv_world: safe_inverse(world),
                        world_aabb,
                        mesh_id: placeholder_mesh_id,
                        pickable: true,
                        two_sided: true,
                        occludes_placed: false,
                    });
                }
            }
        }
    }

    /// Two-phase CPU raycast returning all deduplicated `PickHit`s sorted nearest-first.
    #[cfg(test)]
    pub fn pick_ray(
        &mut self,
        renderer: &Renderer,
        assets: &mut GameAssets,
        ray: &PickRay,
        include_shell: bool,
    ) -> Vec<PickHit> {
        let Some(fast) = FastRay::from_ray(ray) else {
            return Vec::new();
        };
        let mut candidates = std::mem::take(&mut self.pick_candidates_scratch);
        self.collect_pick_candidates_into(
            renderer,
            assets,
            PickFilter::Ray(fast),
            include_shell,
            true,
            &mut candidates,
        );
        let mut hits = if candidates.is_empty() {
            Vec::new()
        } else {
            crate::editor::picking::pick_sorted(ray, &candidates, self.pick_cache.meshes())
        };
        self.pick_candidates_scratch = candidates;
        merge_character_pick_hits(renderer, ray, None, &mut hits);
        hits
    }

    /// Viewport raycast returning unoccluded `Placed` hits (closest-first) and the closest
    /// `Shell`/`Fixture` hit, dropping placed items occluded behind opaque shell/fixture surfaces.
    pub fn pick_viewport_ray(
        &mut self,
        renderer: &Renderer,
        assets: &mut GameAssets,
        ray: &PickRay,
        show_furniture: bool,
    ) -> ViewportPickResult {
        let Some(fast) = FastRay::from_ray(ray) else {
            return ViewportPickResult::default();
        };
        let mut candidates = std::mem::take(&mut self.pick_candidates_scratch);
        self.collect_pick_candidates_into(
            renderer,
            assets,
            PickFilter::Ray(fast),
            true,
            show_furniture,
            &mut candidates,
        );
        let mut res = if candidates.is_empty() {
            ViewportPickResult::default()
        } else {
            pick_viewport_sorted(ray, &candidates, self.pick_cache.meshes())
        };
        self.pick_candidates_scratch = candidates;
        if show_furniture {
            // Match `editor::picking::OCCLUSION_DEPTH_EPS` (1 mm) so characters standing flush
            // against a floor or wall are not occluded by it.
            let max_t = res.first_shell_hit.map(|h| h.t + 1e-3);
            merge_character_pick_hits(renderer, ray, max_t, &mut res.placed_hits);
        }
        res
    }

    /// Two-phase CPU raycast returning the closest surface hit + unit normal for placement snapping.
    pub fn surface_raycast(
        &mut self,
        renderer: &Renderer,
        assets: &mut GameAssets,
        ray: &PickRay,
        exclude_owners: &[SceneOwner],
        show_furniture: bool,
    ) -> Option<PickHit> {
        let fast = FastRay::from_ray(ray)?;
        let mut candidates = std::mem::take(&mut self.pick_candidates_scratch);
        self.collect_pick_candidates_into(
            renderer,
            assets,
            PickFilter::Ray(fast),
            true,
            show_furniture,
            &mut candidates,
        );
        let hit = if candidates.is_empty() {
            None
        } else {
            surface_raycast(ray, &candidates, self.pick_cache.meshes(), exclude_owners)
        };
        self.pick_candidates_scratch = candidates;
        hit
    }

    /// Front-face-only CPU raycast for tests verifying wall-attachment probes.
    #[cfg(test)]
    pub fn surface_raycast_front_face(
        &mut self,
        renderer: &Renderer,
        assets: &mut GameAssets,
        ray: &PickRay,
        exclude_owners: &[SceneOwner],
        show_furniture: bool,
    ) -> Option<PickHit> {
        let fast = FastRay::from_ray(ray)?;
        let mut candidates = std::mem::take(&mut self.pick_candidates_scratch);
        self.collect_pick_candidates_into(
            renderer,
            assets,
            PickFilter::Ray(fast),
            true,
            show_furniture,
            &mut candidates,
        );
        let hit = if candidates.is_empty() {
            None
        } else {
            crate::editor::picking::surface_raycast_front_face(
                ray,
                &candidates,
                self.pick_cache.meshes(),
                exclude_owners,
            )
        };
        self.pick_candidates_scratch = candidates;
        hit
    }

    /// Pre-collects pickable mesh candidates overlapping `(box_min..=box_max)` once so multi-probe
    /// snaps (e.g., 8–9 wall-attachment probes) avoid repeating full-scene traversal per ray.
    pub fn with_nearby_front_face_candidates<R>(
        &mut self,
        renderer: &Renderer,
        assets: &mut GameAssets,
        box_min: Vec3,
        box_max: Vec3,
        show_furniture: bool,
        f: impl FnOnce(
            &ShellCollisionData,
            &[PickInstance],
            &HashMap<u32, crate::editor::picking::PickMesh>,
        ) -> R,
    ) -> R {
        let mut candidates = std::mem::take(&mut self.pick_candidates_scratch);
        self.collect_pick_candidates_into(
            renderer,
            assets,
            PickFilter::Aabb {
                min: box_min,
                max: box_max,
            },
            true,
            show_furniture,
            &mut candidates,
        );
        let result = f(&self.shell_collision, &candidates, self.pick_cache.meshes());
        self.pick_candidates_scratch = candidates;
        result
    }

    /// Screen-space box/marquee selection over visible `SceneOwner::Placed(id)` bounds,
    /// filtering against the rendered Reverse-Z depth buffer when a matching depth frame exists.
    pub fn marquee_select(
        &mut self,
        renderer: &mut Renderer,
        view_proj: Mat4,
        rect_min_px: [f32; 2],
        rect_max_px: [f32; 2],
        viewport_size: [f32; 2],
        show_furniture: bool,
    ) -> Vec<ObjectId> {
        if !show_furniture || !renderer.is_dynamic_scene_enabled() {
            return Vec::new();
        }
        let mut instances = Vec::new();
        renderer.for_each_visible_owner_bounds(|tag, world, world_aabb| {
            let Some(owner) = SceneOwner::from_owner_tag(tag) else {
                return;
            };
            if !matches!(owner, SceneOwner::Placed(_)) {
                return;
            }
            instances.push(PickInstance {
                owner,
                world,
                inv_world: Mat4::IDENTITY,
                world_aabb,
                mesh_id: 0,
                pickable: true,
                two_sided: true,
                occludes_placed: false,
            });
        });
        let mut selected = marquee_select(
            view_proj,
            rect_min_px,
            rect_max_px,
            viewport_size,
            &instances,
        );
        if selected.is_empty() {
            return selected;
        }
        let tags: Vec<OwnerTag> = selected
            .iter()
            .map(|&id| SceneOwner::Placed(id).to_owner_tag())
            .collect();
        if let Some(flags) = renderer.filter_marquee_visible_owners(
            view_proj,
            rect_min_px,
            rect_max_px,
            viewport_size,
            show_furniture,
            &tags,
        ) && flags.len() == selected.len()
        {
            let mut idx = 0usize;
            selected.retain(|_| {
                let keep = flags[idx];
                idx += 1;
                keep
            });
        }
        selected
    }
}
