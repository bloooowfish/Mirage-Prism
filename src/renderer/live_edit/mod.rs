pub(crate) mod fixtures;
pub(crate) mod handles;
pub(crate) mod marquee_gpu;
pub(crate) mod pick_cache;
pub(crate) mod splice;
pub(crate) mod tier1;

#[cfg(test)]
#[path = "../../tests/sqpack/gpu_atomic.rs"]
mod atomic_tests;
#[cfg(test)]
pub(crate) mod test_failures {
    use std::cell::Cell;

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub(crate) enum FailurePoint {
        Delta(usize),
        BatchLayout,
        Rebuild,
    }
    thread_local! { static NEXT: Cell<Option<FailurePoint>> = const { Cell::new(None) }; }
    pub(crate) fn fail_next(point: FailurePoint) {
        NEXT.set(Some(point));
    }
    pub(crate) fn device_lost_error() -> anyhow::Error {
        super::SceneStateUncertain(windows::core::Error::from_hresult(
            windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_REMOVED,
        ))
        .into()
    }
    pub(super) fn check(point: FailurePoint) -> anyhow::Result<()> {
        if NEXT.get() == Some(point) {
            NEXT.set(None);
            anyhow::bail!("injected failure at {point:?}");
        }
        Ok(())
    }
}

use std::collections::HashMap;

use anyhow::Result;
use glam::{Mat4, Vec3};

use crate::assets::GameAssets;
use crate::assets::light_clip::LightClipTable;
use crate::editor::delta::SceneDelta;
use crate::editor::document::AtmosphereSettings;
use crate::editor::picking::{
    PickHit, PickInstance, PickRay, ViewportPickResult, marquee_select, pick_viewport_sorted,
    ray_aabb, surface_raycast,
};
use crate::editor::scene_adapter::SceneInput;
use crate::renderer::Renderer;
use crate::renderer::batches::InitialBatchMeta;
use crate::renderer::character::PublishedCharacterMeta;
use crate::renderer::gpu_cache::GpuCache;
use crate::renderer::live_edit::handles::{
    BatchMeta, LiveHandleIndex, ObjectGpuHandle, safe_inverse,
};
use crate::renderer::live_edit::pick_cache::PickMeshCache;
use crate::renderer::types::PreparedBatch;
use crate::renderer::vfx::VfxRenderer;
use crate::scene::ids::{ObjectId, SceneOwner, ZoneScope};
use crate::scene::{FixtureMount, MdlQuickMeta, Scene};

/// Resident incremental live-edit state stored strictly inside `SceneGpuData::live_edit`.
/// Stays `None` in headless CLI (`--benchmark`, `--screenshot`) for zero overhead.
pub(crate) struct LiveEditRuntime {
    pub(crate) gpu: GpuCache,
    pub(crate) index: LiveHandleIndex,
    pub(crate) pick_cache: PickMeshCache,
    pub(crate) marquee_gpu: Option<marquee_gpu::MarqueeGpuPicker>,
    pub(crate) mdl_meta_cache: HashMap<String, MdlQuickMeta>,
    pub(crate) catalog_radius_cache: HashMap<(ZoneScope, u16), f32>,
    pub(crate) light_clips: LightClipTable,
    pub(crate) fixture_mounts: Vec<FixtureMount>,
    pub(crate) active_scope: ZoneScope,
    pub(crate) pending_atmosphere: Option<AtmosphereSettings>,
    pub(crate) overlay: Option<crate::renderer::editor_overlay::EditorOverlayRenderer>,
}

#[derive(Debug)]
struct SceneStateUncertain(windows::core::Error);
impl std::error::Error for SceneStateUncertain {}
impl std::fmt::Display for SceneStateUncertain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "live scene device unavailable: {}", self.0)
    }
}

pub(crate) fn is_scene_state_uncertain(error: &anyhow::Error) -> bool {
    scene_device_removed_reason(error).is_some()
}

pub(crate) fn scene_device_removed_reason(error: &anyhow::Error) -> Option<windows::core::HRESULT> {
    crate::logging::original_error(error)
        .downcast_ref::<SceneStateUncertain>()
        .map(|err| err.0.code())
}

enum PreparedDelta<'a> {
    Simple(&'a SceneDelta),
    Object(Box<splice::PreparedObject>),
    Fixture(fixtures::PreparedFixture),
}

impl LiveEditRuntime {
    pub(in crate::renderer) fn from_initial_scene(
        gpu: GpuCache,
        scene: &Scene,
        batches: &[PreparedBatch],
        initial_meta: Vec<InitialBatchMeta>,
        vfx: &mut VfxRenderer,
    ) -> Self {
        let scene_diag = if scene.bounds_min.is_finite() && scene.bounds_max.is_finite() {
            (scene.bounds_max - scene.bounds_min).length()
        } else {
            100.0
        };
        let (batch_metas, default_stains): (Vec<BatchMeta>, Vec<Vec<[f32; 3]>>) = initial_meta
            .into_iter()
            .map(|m| {
                (
                    BatchMeta {
                        key: m.key,
                        is_bg_change_slot: m.is_bg_change_slot,
                        default_mtrl_path: m.default_mtrl_path,
                        texture_paths: m.texture_paths,
                    },
                    m.default_stains,
                )
            })
            .unzip();

        let owner_worlds = &scene.owner_worlds;
        vfx.init_live_owner_index(owner_worlds);

        let mut index = LiveHandleIndex::new(scene_diag);
        index.populate_initial(
            batches,
            batch_metas,
            &default_stains,
            &scene.point_lights,
            owner_worlds,
        );
        for (&owner, handle) in &mut index.handles {
            handle.has_vfx = vfx.has_owner(owner);
            handle.vfx_disabled = scene.vfx_disabled_owners.contains(&owner);
            if handle.has_vfx && (handle.editor_hidden || handle.vfx_disabled) {
                vfx.set_owner_hidden(owner, true);
            }
        }
        for &owner in &scene.missing_owners {
            let world = owner_worlds.get(&owner).copied().unwrap_or(Mat4::IDENTITY);
            let mut handle = handles::ObjectGpuHandle::new(world, None);
            handle.is_placeholder = true;
            handle.editor_hidden = scene.missing_hidden_owners.contains(&owner);
            handles::recompute_handle_aabb(&mut handle, batches);
            index.handles.insert(owner, handle);
        }

        Self {
            gpu,
            index,
            pick_cache: PickMeshCache::new(),
            marquee_gpu: None,
            mdl_meta_cache: scene.mdl_meta_cache.clone(),
            catalog_radius_cache: HashMap::new(),
            light_clips: scene.light_clips.clone(),
            fixture_mounts: scene.fixture_mounts.clone(),
            active_scope: ZoneScope::Interior,
            pending_atmosphere: None,
            overlay: None,
        }
    }
}

fn collect_ray_pick_candidates(
    renderer: &mut Renderer,
    assets: &mut GameAssets,
    ray: &PickRay,
    include_shell: bool,
    show_furniture: bool,
) -> Vec<PickInstance> {
    let mut candidates = Vec::new();
    let scene_gpu = &mut renderer.scene_gpu;
    let Some(rt) = scene_gpu.live_edit.as_mut() else {
        return candidates;
    };

    for (bi, batch) in scene_gpu.batches.iter().enumerate() {
        if batch.is_lightshaft || batch.instances.is_empty() {
            continue;
        }
        if !batch.any_always_visible
            && ray_aabb(ray, batch.batch_aabb_min, batch.batch_aabb_max).is_none()
        {
            continue;
        }
        let Some(Some(meta)) = rt.index.batch_meta.get(bi) else {
            continue;
        };
        let mdl_path = meta.key.mdl_path.as_str();
        let mesh_idx = meta.key.mesh_idx;

        let batch_occludes = !batch.is_transparent && !batch.is_water && !batch.is_decal;
        for inst in &batch.instances {
            if !inst.visible {
                continue;
            }
            let is_placed = matches!(inst.owner, SceneOwner::Placed(_));
            if (is_placed && !show_furniture) || (!is_placed && !include_shell) {
                continue;
            }
            if ray_aabb(ray, inst.aabb_min, inst.aabb_max).is_none() {
                continue;
            }
            let Some(mesh_id) = rt
                .pick_cache
                .get_or_load_mesh_id(assets, mdl_path, mesh_idx)
            else {
                continue;
            };
            candidates.push(PickInstance {
                owner: inst.owner,
                world: inst.world,
                inv_world: safe_inverse(inst.world),
                world_aabb: (inst.aabb_min, inst.aabb_max),
                mesh_id,
                pickable: true,
                two_sided: is_placed || batch.two_sided,
                occludes_placed: !is_placed && batch_occludes,
            });
        }
    }
    if show_furniture
        && rt
            .index
            .handles
            .values()
            .any(|h| h.is_placeholder && !h.editor_hidden)
    {
        let placeholder_mesh_id = rt.pick_cache.get_or_create_placeholder_box_mesh_id();
        for (&owner, handle) in &rt.index.handles {
            if !handle.is_placeholder || handle.editor_hidden {
                continue;
            }
            if ray_aabb(ray, handle.world_aabb.0, handle.world_aabb.1).is_none() {
                continue;
            }
            candidates.push(PickInstance {
                owner,
                world: handle.owner_world,
                inv_world: safe_inverse(handle.owner_world),
                world_aabb: handle.world_aabb,
                mesh_id: placeholder_mesh_id,
                pickable: true,
                two_sided: true,
                occludes_placed: false,
            });
        }
    }
    candidates
}

pub(super) fn register_character_handles(
    index: &mut LiveHandleIndex,
    characters: &[PublishedCharacterMeta],
) {
    for meta in characters {
        let Some(id) = ObjectId::new(meta.user_tag) else {
            continue;
        };
        let owner = SceneOwner::Placed(id);
        let handle = index
            .handles
            .entry(owner)
            .or_insert_with(|| ObjectGpuHandle::new(meta.world, Some(meta.user_tag as u32)));
        handle.owner_world = meta.world;
        handle.character_handle = Some(meta.handle);
        handle.editor_hidden = meta.hidden;
        if handle.instances.is_empty() || !handle.has_valid_bounds() {
            handle.world_aabb = meta.bounds.world_aabb;
        } else {
            handle.world_aabb = (
                handle.world_aabb.0.min(meta.bounds.world_aabb.0),
                handle.world_aabb.1.max(meta.bounds.world_aabb.1),
            );
        }
    }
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
        let Some(id) = ObjectId::new(ch.user_tag) else {
            continue;
        };
        let owner = SceneOwner::Placed(id);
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

impl Renderer {
    pub(in crate::renderer) fn sync_live_edit_initial_characters(&mut self) {
        if self.scene_gpu.live_edit.is_none() {
            return;
        }
        let chars = self.initial_character_handles();
        if chars.is_empty() {
            return;
        }
        if let Some(rt) = self.scene_gpu.live_edit.as_mut() {
            register_character_handles(&mut rt.index, &chars);
        }
    }
    #[cfg(test)]
    pub(crate) fn bg_batch_instance_counts(&self) -> Vec<(usize, usize)> {
        self.scene_gpu
            .batches
            .iter()
            .enumerate()
            .map(|(i, b)| (i, b.instances.len()))
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn pick_cache_bytes(&self) -> usize {
        self.scene_gpu
            .live_edit
            .as_ref()
            .map_or(0, |rt| rt.pick_cache.total_bytes())
    }

    #[cfg_attr(not(test), expect(dead_code, reason = "wired in M3 editor UI"))]
    pub fn is_live_edit_enabled(&self) -> bool {
        self.scene_gpu.live_edit.is_some()
    }

    pub fn take_pending_atmosphere(&mut self) -> Option<AtmosphereSettings> {
        self.scene_gpu
            .live_edit
            .as_mut()
            .and_then(|rt| rt.pending_atmosphere.take())
    }

    pub fn scene_bounds(&self) -> (Vec3, Vec3) {
        (self.scene_gpu.bounds_min, self.scene_gpu.bounds_max)
    }

    pub fn owner_world_aabb(&self, owner: SceneOwner) -> Option<(Vec3, Vec3)> {
        self.scene_gpu
            .live_edit
            .as_ref()
            .and_then(|rt| rt.index.handles.get(&owner))
            .filter(|h| h.has_valid_bounds())
            .map(|h| h.world_aabb)
    }

    #[cfg_attr(not(test), expect(dead_code, reason = "wired in M3 editor UI"))]
    pub fn owner_instance_count(&self, owner: SceneOwner) -> usize {
        self.scene_gpu
            .live_edit
            .as_ref()
            .and_then(|rt| rt.index.handles.get(&owner))
            .map_or(0, |h| h.instances.len())
    }

    pub fn cached_catalog_collision_radius(
        &self,
        scope: ZoneScope,
        catalog_id: u16,
    ) -> Option<f32> {
        self.scene_gpu
            .live_edit
            .as_ref()?
            .catalog_radius_cache
            .get(&(scope, catalog_id))
            .copied()
    }

    pub fn resolve_catalog_collision_radius(
        &mut self,
        assets: &mut GameAssets,
        scope: ZoneScope,
        catalog_id: u16,
    ) -> f32 {
        use crate::editor::delta::ObjectBuildSpec;
        use crate::editor::shell_collision::{
            DEFAULT_ITEM_COLLISION_RADIUS, compute_item_collision_radius,
        };

        let key = (scope, catalog_id);
        let Some(rt) = self.scene_gpu.live_edit.as_mut() else {
            return DEFAULT_ITEM_COLLISION_RADIUS;
        };
        if let Some(&r) = rt.catalog_radius_cache.get(&key) {
            return r;
        }
        let is_employment_permit = scope == ZoneScope::Interior
            && assets
                .furniture
                .get(&catalog_id)
                .is_some_and(|entry| entry.employment_npc_list_id().is_some());
        let retail_r = if is_employment_permit {
            None
        } else {
            Scene::resolve_retail_collision_radius(
                assets,
                &mut rt.mdl_meta_cache,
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
            Scene::build_single_object(
                assets,
                &rt.light_clips,
                &mut rt.mdl_meta_cache,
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
        if rt.catalog_radius_cache.len() >= 512 {
            rt.catalog_radius_cache.clear();
        }
        rt.catalog_radius_cache.insert(key, r);
        r
    }

    pub fn rebuild_shell(&mut self, assets: &mut GameAssets, input: &SceneInput) -> Result<()> {
        let result = fixtures::rebuild_shell(self, assets, input);
        self.finish_live_edit(assets, result)
    }

    fn finish_live_edit(&mut self, assets: &mut GameAssets, result: Result<()>) -> Result<()> {
        result.map_err(|err| {
            // Pending resources have been dropped; only the published scene protects cache entries.
            splice::gc_gpu_cache_if_needed(self, splice::GPU_CACHE_SOFT_CAP_TEX_BYTES);
            assets.trim_raw_cache(64);
            assets.cap_reader_pool(8);
            if is_scene_state_uncertain(&err) {
                return err;
            }
            if let Err(status) = self.live_device_status() {
                err.context(status)
            } else {
                err
            }
        })
    }

    fn live_device_status(&self) -> std::result::Result<(), SceneStateUncertain> {
        // SAFETY: The retained device is valid for this read-only status query.
        unsafe { self.gpu.device.GetDeviceRemovedReason() }.map_err(SceneStateUncertain)
    }

    pub fn apply_scene_deltas(
        &mut self,
        assets: &mut GameAssets,
        deltas: &[SceneDelta],
        rebuild_input: Option<&SceneInput>,
    ) -> Result<()> {
        if self.scene_gpu.live_edit.is_none() || deltas.is_empty() {
            return Ok(());
        }
        if deltas.iter().any(delta_invalidates_depth) {
            self.history.last_depth_valid = false;
        }
        if deltas
            .iter()
            .any(|delta| matches!(delta, SceneDelta::RebuildShell { .. }))
        {
            let input = rebuild_input.ok_or_else(|| {
                anyhow::anyhow!("a shell rebuild requires the proposed scene input")
            })?;
            return self.rebuild_shell(assets, input);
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
            self.live_device_status()?;
            #[cfg(test)]
            for i in 1..=deltas.len() {
                test_failures::check(test_failures::FailurePoint::Delta(i))?;
            }
            for delta in deltas {
                self.publish_simple_delta(assets, delta);
            }
            return Ok(());
        }
        let result = self.prepare_and_publish(assets, deltas);
        self.finish_live_edit(assets, result)
    }

    fn prepare_and_publish(
        &mut self,
        assets: &mut GameAssets,
        deltas: &[SceneDelta],
    ) -> Result<()> {
        let mut plan = splice::ResourcePlan::new(self);
        let mut prepared = Vec::with_capacity(deltas.len());
        for delta in deltas {
            #[cfg(test)]
            test_failures::check(test_failures::FailurePoint::Delta(prepared.len() + 1))?;
            prepared.push(match delta {
                SceneDelta::AddObject(spec) | SceneDelta::ReplaceObject(spec) => {
                    PreparedDelta::Object(Box::new(splice::prepare_placed(
                        self, assets, &mut plan, spec,
                    )?))
                }
                SceneDelta::SetFixtureStyle {
                    slot,
                    fixture_id,
                    stain,
                } => PreparedDelta::Fixture(fixtures::prepare_fixture(
                    self,
                    assets,
                    &mut plan,
                    *slot,
                    *fixture_id,
                    *stain,
                )?),
                other => PreparedDelta::Simple(other),
            });
        }
        self.live_device_status()?;
        for delta in prepared {
            match delta {
                PreparedDelta::Simple(delta) => self.publish_simple_delta(assets, delta),
                PreparedDelta::Object(owner)
                | PreparedDelta::Fixture(fixtures::PreparedFixture::Mount(owner)) => {
                    splice::publish_object(self, &plan.batches, *owner)
                }
                PreparedDelta::Fixture(fixtures::PreparedFixture::Material(material)) => {
                    fixtures::publish_wall_material(self, &plan.batches, material)
                }
            }
        }
        drop(plan);
        if let Some(rt) = self.scene_gpu.live_edit.as_mut() {
            rt.gpu.clear_prefetch_cache();
        }
        assets.trim_raw_cache(64);
        assets.cap_reader_pool(8);
        splice::gc_gpu_cache_if_needed(self, splice::GPU_CACHE_SOFT_CAP_TEX_BYTES);
        splice::refresh_stats(self);
        Ok(())
    }

    fn publish_simple_delta(&mut self, assets: &GameAssets, delta: &SceneDelta) {
        match delta {
            SceneDelta::BeginDrag { ids, .. } => tier1::apply_begin_drag(self, ids),
            SceneDelta::EndDrag { ids, .. } => tier1::apply_end_drag(self, ids),
            SceneDelta::SetTransform {
                id,
                transform,
                teleport,
                ..
            } => tier1::apply_set_transform(self, *id, transform.to_mat4(), *teleport),
            SceneDelta::SetHidden { id, hidden, .. } => tier1::apply_set_hidden(self, *id, *hidden),
            SceneDelta::SetVfxDisabled {
                id, vfx_disabled, ..
            } => tier1::apply_set_vfx_disabled(self, *id, *vfx_disabled),
            SceneDelta::SetStain { id, stain, .. } => {
                tier1::apply_set_stain(self, assets, SceneOwner::Placed(*id), *stain);
            }
            SceneDelta::SetFixtureStain { slot, stain } => {
                tier1::apply_set_stain(self, assets, SceneOwner::Fixture(*slot), *stain);
            }
            SceneDelta::UpdateAtmosphere(atmo) => {
                if let Some(wid) = atmo.weather_id {
                    self.sync_active_weather(wid);
                }
                if let Some(rt) = self.scene_gpu.live_edit.as_mut() {
                    rt.pending_atmosphere = Some(*atmo);
                }
            }
            SceneDelta::RemoveObject { id, .. } => {
                splice::remove_owner(self, SceneOwner::Placed(*id));
            }
            SceneDelta::AddObject(_)
            | SceneDelta::ReplaceObject(_)
            | SceneDelta::SetFixtureStyle { .. }
            | SceneDelta::RebuildShell { .. } => {
                unreachable!("structural deltas are published through their prepared resources")
            }
        }
    }

    /// Two-phase CPU raycast returning all deduplicated `PickHit`s sorted nearest-first.
    #[cfg(test)]
    pub fn pick_ray(
        &mut self,
        assets: &mut GameAssets,
        ray: &PickRay,
        include_shell: bool,
    ) -> Vec<PickHit> {
        let candidates = collect_ray_pick_candidates(self, assets, ray, include_shell, true);
        let mut hits = if candidates.is_empty() {
            Vec::new()
        } else if let Some(rt) = self.scene_gpu.live_edit.as_ref() {
            crate::editor::picking::pick_sorted(ray, &candidates, rt.pick_cache.meshes())
        } else {
            return Vec::new();
        };
        merge_character_pick_hits(self, ray, None, &mut hits);
        hits
    }

    /// Viewport raycast returning unoccluded `Placed` hits (closest-first) and the closest
    /// `Shell`/`Fixture` hit, dropping placed items occluded behind opaque shell/fixture surfaces.
    pub fn pick_viewport_ray(
        &mut self,
        assets: &mut GameAssets,
        ray: &PickRay,
        show_furniture: bool,
    ) -> ViewportPickResult {
        let candidates = collect_ray_pick_candidates(self, assets, ray, true, show_furniture);
        let mut res = if candidates.is_empty() {
            ViewportPickResult::default()
        } else if let Some(rt) = self.scene_gpu.live_edit.as_ref() {
            pick_viewport_sorted(ray, &candidates, rt.pick_cache.meshes())
        } else {
            return ViewportPickResult::default();
        };
        if show_furniture {
            // Match `editor::picking::OCCLUSION_DEPTH_EPS` (1 mm) so characters standing flush
            // against a floor or wall are not occluded by it.
            let max_t = res.first_shell_hit.map(|h| h.t + 1e-3);
            merge_character_pick_hits(self, ray, max_t, &mut res.placed_hits);
        }
        res
    }

    /// Two-phase CPU raycast returning the closest surface hit + unit normal for placement snapping.
    pub fn surface_raycast(
        &mut self,
        assets: &mut GameAssets,
        ray: &PickRay,
        exclude_owners: &[SceneOwner],
        show_furniture: bool,
    ) -> Option<PickHit> {
        let candidates = collect_ray_pick_candidates(self, assets, ray, true, show_furniture);
        if candidates.is_empty() {
            return None;
        }
        let rt = self.scene_gpu.live_edit.as_ref()?;
        surface_raycast(ray, &candidates, rt.pick_cache.meshes(), exclude_owners)
    }

    /// Front-face-only CPU raycast for wall-attachment probes so back faces never invert normals.
    pub fn surface_raycast_front_face(
        &mut self,
        assets: &mut GameAssets,
        ray: &PickRay,
        exclude_owners: &[SceneOwner],
        show_furniture: bool,
    ) -> Option<PickHit> {
        let candidates = collect_ray_pick_candidates(self, assets, ray, true, show_furniture);
        if candidates.is_empty() {
            return None;
        }
        let rt = self.scene_gpu.live_edit.as_ref()?;
        crate::editor::picking::surface_raycast_front_face(
            ray,
            &candidates,
            rt.pick_cache.meshes(),
            exclude_owners,
        )
    }

    /// Screen-space box/marquee selection over visible `SceneOwner::Placed(id)` bounds,
    /// filtering against the rendered Reverse-Z depth buffer to exclude items occluded behind
    /// walls, floors, partitions, or other opaque surfaces (falling back to frustum selection when
    /// no matching depth frame exists or in wireframe mode).
    pub fn marquee_select(
        &mut self,
        view_proj: Mat4,
        rect_min_px: [f32; 2],
        rect_max_px: [f32; 2],
        viewport_size: [f32; 2],
        show_furniture: bool,
    ) -> Vec<ObjectId> {
        if !show_furniture {
            return Vec::new();
        }
        let mut selected = {
            let Some(rt) = self.scene_gpu.live_edit.as_ref() else {
                return Vec::new();
            };
            let instances: Vec<PickInstance> = rt
                .index
                .handles
                .iter()
                .filter_map(|(&owner, handle)| {
                    if !matches!(owner, SceneOwner::Placed(_))
                        || handle.editor_hidden
                        || !handle.has_valid_bounds()
                    {
                        return None;
                    }
                    Some(PickInstance {
                        owner,
                        world: handle.owner_world,
                        inv_world: safe_inverse(handle.owner_world),
                        world_aabb: handle.world_aabb,
                        mesh_id: 0,
                        pickable: true,
                        two_sided: true,
                        occludes_placed: false,
                    })
                })
                .collect();
            marquee_select(
                view_proj,
                rect_min_px,
                rect_max_px,
                viewport_size,
                &instances,
            )
        };
        if selected.is_empty() {
            return selected;
        }

        let Some((view, proj)) = self
            .history
            .matching_depth_view_and_proj(view_proj, show_furniture)
        else {
            return selected;
        };
        let full_size = [self.gpu.targets.width, self.gpu.targets.height];
        let Some(bounds) =
            marquee_gpu::marquee_pixel_bounds(rect_min_px, rect_max_px, viewport_size, full_size)
        else {
            return Vec::new();
        };
        let Some(rt) = self.scene_gpu.live_edit.as_mut() else {
            return selected;
        };
        if rt.marquee_gpu.is_none() {
            match marquee_gpu::MarqueeGpuPicker::new(&self.gpu.device) {
                Ok(picker) => rt.marquee_gpu = Some(picker),
                Err(_) => {
                    tracing::warn!(
                        target: "mirage_prism::renderer::d3d11",
                        operation = "marquee_gpu_init",
                        "Falling back to frustum marquee selection"
                    );
                    return selected;
                }
            }
        }
        let Some(picker) = rt.marquee_gpu.as_mut() else {
            return selected;
        };
        let pass_ctx = marquee_gpu::MarqueeGpuContext {
            device: &self.gpu.device,
            ctx: &self.gpu.ctx,
            depth_dsv: &self.gpu.targets.depth_dsv,
            depth_copy_srv: &self.gpu.targets.depth_copy_srv,
            bs_opaque: &self.states.bs_opaque,
            linear_wrap: &self.states.linear_wrap,
            full_size,
            bounds,
            view,
            proj,
        };
        match picker.filter_visible_candidates(
            &pass_ctx,
            &selected,
            &rt.index.handles,
            &self.scene_gpu.batches,
            self.scene_gpu.characters.as_mut(),
        ) {
            Ok(flags) if flags.len() == selected.len() => {
                let mut idx = 0usize;
                selected.retain(|_| {
                    let keep = flags[idx];
                    idx += 1;
                    keep
                });
            }
            Ok(_) => {}
            Err(_) => {
                tracing::warn!(
                    target: "mirage_prism::renderer::d3d11",
                    operation = "marquee_gpu_filter",
                    "GPU marquee visibility pass failed; falling back to frustum selection"
                );
            }
        }
        selected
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
