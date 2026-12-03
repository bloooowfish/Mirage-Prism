pub mod handles;
pub mod marquee_gpu;
pub(crate) mod splice;
pub(crate) mod tier1;

#[cfg(any(test, feature = "test-hooks"))]
pub mod test_failures {
    use std::cell::Cell;

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub enum FailurePoint {
        Delta(usize),
        BatchLayout,
        Rebuild,
    }
    thread_local! { static NEXT: Cell<Option<FailurePoint>> = const { Cell::new(None) }; }
    pub fn fail_next(point: FailurePoint) {
        NEXT.set(Some(point));
    }
    pub fn device_lost_error() -> anyhow::Error {
        super::SceneStateUncertain(windows::core::Error::from_hresult(
            windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_REMOVED,
        ))
        .into()
    }
    pub fn check(point: FailurePoint) -> anyhow::Result<()> {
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
use crate::renderer::Renderer;
use crate::renderer::batches::InitialBatchMeta;
use crate::renderer::character::PublishedCharacterMeta;
use crate::renderer::dynamic_scene::handles::{
    BatchMeta, DynamicHandleIndex, OwnerGpuHandle, merge_bounds, recompute_handle_aabb,
    safe_inverse,
};
use crate::renderer::gpu_cache::GpuCache;
use crate::renderer::types::PreparedBatch;
use crate::renderer::vfx::VfxRenderer;
use crate::scene::{MdlQuickMeta, OwnerTag, Scene};

pub use self::handles::BatchKey;
pub use self::splice::{
    DynamicSceneTransaction, OwnerPatchPrepareSpec, PreparedMaterialSwap, PreparedOwnerPatch,
};

/// Read-only view of one pickable GPU batch instance exposed for CPU picking layers.
#[derive(Clone, Copy, Debug)]
pub struct PickableInstanceRef<'a> {
    pub owner: OwnerTag,
    pub mdl_path: &'a str,
    pub mesh_idx: usize,
    pub world: Mat4,
    pub inv_world: Mat4,
    pub aabb_min: Vec3,
    pub aabb_max: Vec3,
    pub two_sided: bool,
    pub batch_occludes: bool,
}

/// Resident incremental dynamic-scene state stored strictly inside `SceneGpuData::dynamic_scene`.
/// Stays `None` in headless CLI (`--benchmark`, `--screenshot`) for zero overhead.
pub(crate) struct DynamicSceneRuntime {
    pub(crate) gpu: GpuCache,
    pub(crate) index: DynamicHandleIndex,
    pub(crate) marquee_gpu: Option<marquee_gpu::MarqueeGpuPicker>,
    pub(crate) mdl_meta_cache: HashMap<String, MdlQuickMeta>,
    pub(crate) light_clips: LightClipTable,
}

#[derive(Debug)]
struct SceneStateUncertain(windows::core::Error);
impl std::error::Error for SceneStateUncertain {}
impl std::fmt::Display for SceneStateUncertain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "live scene device unavailable: {}", self.0)
    }
}

pub fn is_scene_state_uncertain(error: &anyhow::Error) -> bool {
    scene_device_removed_reason(error).is_some()
}

pub fn scene_device_removed_reason(error: &anyhow::Error) -> Option<windows::core::HRESULT> {
    error
        .chain()
        .find_map(|cause| cause.downcast_ref::<SceneStateUncertain>())
        .map(|err| err.0.code())
}

impl DynamicSceneRuntime {
    pub(crate) fn from_initial_scene(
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

        let mut index = DynamicHandleIndex::new(scene_diag);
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
            let mut handle = OwnerGpuHandle::new(world, None);
            handle.placeholder_local_bounds = Some(
                scene
                    .missing_placeholder_bounds
                    .get(&owner)
                    .copied()
                    .unwrap_or((Vec3::new(-0.32, 0.0, -0.32), Vec3::new(0.32, 0.64, 0.32))),
            );
            handle.editor_hidden = scene.missing_hidden_owners.contains(&owner);
            recompute_handle_aabb(&mut handle, batches);
            index.handles.insert(owner, handle);
        }

        Self {
            gpu,
            index,
            marquee_gpu: None,
            mdl_meta_cache: scene.mdl_meta_cache.clone(),
            light_clips: scene.light_clips.clone(),
        }
    }
}

pub(super) fn register_character_handles(
    index: &mut DynamicHandleIndex,
    characters: &[PublishedCharacterMeta],
) {
    for meta in characters {
        let owner = OwnerTag(meta.user_tag);
        if owner == OwnerTag::WORLD {
            continue;
        }
        let handle = index
            .handles
            .entry(owner)
            .or_insert_with(|| OwnerGpuHandle::new(meta.world, Some(meta.user_tag as u32)));
        handle.owner_world = meta.world;
        handle.character_handle = Some(meta.handle);
        handle.editor_hidden = meta.hidden;
        if handle.instances.is_empty() || !handle.has_valid_bounds() {
            handle.world_aabb = meta.bounds.world_aabb;
            handle.local_aabb = meta.owner_local_aabb;
        } else {
            handle.world_aabb = merge_bounds(handle.world_aabb, meta.bounds.world_aabb);
            handle.local_aabb = merge_bounds(handle.local_aabb, meta.owner_local_aabb);
        }
    }
}

#[cfg(any(test, feature = "test-hooks"))]
#[derive(Debug, PartialEq)]
pub struct DynamicBatchSnapshot {
    pub key: Option<BatchKey>,
    pub owners: Vec<(OwnerTag, Mat4, Option<usize>)>,
    pub bounds: (Vec3, Vec3),
}

impl Renderer {
    pub(crate) fn sync_dynamic_scene_initial_characters(&mut self) {
        if self.scene_gpu.dynamic_scene.is_none() {
            return;
        }
        let chars = self.initial_character_handles();
        if chars.is_empty() {
            return;
        }
        if let Some(rt) = self.scene_gpu.dynamic_scene.as_mut() {
            register_character_handles(&mut rt.index, &chars);
        }
    }

    #[cfg(any(test, feature = "test-hooks"))]
    pub fn bg_batch_instance_counts(&self) -> Vec<(usize, usize)> {
        self.scene_gpu
            .batches
            .iter()
            .enumerate()
            .map(|(i, b)| (i, b.instances.len()))
            .collect()
    }

    #[cfg(any(test, feature = "test-hooks"))]
    pub fn dynamic_scene_batch_snapshots(&self) -> Vec<DynamicBatchSnapshot> {
        let gpu = &self.scene_gpu;
        let index = &gpu
            .dynamic_scene
            .as_ref()
            .expect("dynamic scene active")
            .index;
        gpu.batches
            .iter()
            .enumerate()
            .map(|(bi, batch)| {
                for (ii, instance) in batch.instances.iter().enumerate() {
                    if instance.owner != OwnerTag::WORLD {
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
                DynamicBatchSnapshot {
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

    #[cfg(any(test, feature = "test-hooks"))]
    pub fn dynamic_scene_animated_instances(&self) -> &[(usize, usize)] {
        &self.scene_gpu.animated_batch_instances
    }

    #[cfg(any(test, feature = "test-hooks"))]
    pub fn dynamic_scene_light_alive(&self) -> &[bool] {
        &self.scene_gpu.light_alive
    }

    #[cfg(any(test, feature = "test-hooks"))]
    pub fn dynamic_scene_owner_bg_change_materials(&self, owner: OwnerTag) -> Vec<String> {
        let Some(rt) = self.scene_gpu.dynamic_scene.as_ref() else {
            return Vec::new();
        };
        let Some(handle) = rt.index.handles.get(&owner) else {
            return Vec::new();
        };
        handle
            .instances
            .iter()
            .filter_map(|r| rt.index.batch_meta[r.batch_idx].as_ref())
            .filter(|m| m.is_bg_change_slot)
            .map(|m| m.key.mtrl_path.clone())
            .collect()
    }

    #[cfg(any(test, feature = "test-hooks"))]
    pub fn set_env_map_path_for_test(&mut self, path: Option<String>) {
        self.scene_gpu.env.env_map_path = path;
    }

    #[cfg(any(test, feature = "test-hooks"))]
    pub fn reflection_srv_raw_for_test(&self) -> *mut std::ffi::c_void {
        use windows::core::Interface;
        self.scene_gpu.reflection_srv.as_raw()
    }

    pub fn is_dynamic_scene_enabled(&self) -> bool {
        self.scene_gpu.dynamic_scene.is_some()
    }

    pub fn scene_bounds(&self) -> (Vec3, Vec3) {
        (self.scene_gpu.bounds_min, self.scene_gpu.bounds_max)
    }

    pub fn owner_world_aabb(&self, owner: OwnerTag) -> Option<(Vec3, Vec3)> {
        self.scene_gpu
            .dynamic_scene
            .as_ref()
            .and_then(|rt| rt.index.handles.get(&owner))
            .filter(|h| h.has_valid_bounds())
            .map(|h| h.world_aabb)
    }

    pub fn owner_obb(&self, owner: OwnerTag) -> Option<(Mat4, Vec3, Vec3)> {
        let handle = self
            .scene_gpu
            .dynamic_scene
            .as_ref()
            .and_then(|rt| rt.index.handles.get(&owner))?;
        if handle.has_valid_local_bounds() {
            Some((handle.owner_world, handle.local_aabb.0, handle.local_aabb.1))
        } else if handle.has_valid_bounds() {
            Some((Mat4::IDENTITY, handle.world_aabb.0, handle.world_aabb.1))
        } else {
            None
        }
    }

    pub fn owner_instance_count(&self, owner: OwnerTag) -> usize {
        self.scene_gpu
            .dynamic_scene
            .as_ref()
            .and_then(|rt| rt.index.handles.get(&owner))
            .map_or(0, |h| h.instances.len())
    }

    pub fn invalidate_depth_history(&mut self) {
        self.history.last_depth_valid = false;
    }

    pub fn check_dynamic_device_status(&self) -> Result<()> {
        // SAFETY: The retained device is valid for this read-only status query.
        unsafe { self.gpu.device.GetDeviceRemovedReason() }
            .map_err(SceneStateUncertain)
            .map_err(Into::into)
    }

    pub fn finish_dynamic_edit(
        &mut self,
        assets: &mut GameAssets,
        result: Result<()>,
    ) -> Result<()> {
        result.map_err(|err| {
            splice::gc_gpu_cache_if_needed(self, splice::GPU_CACHE_SOFT_CAP_TEX_BYTES);
            assets.trim_raw_cache(64);
            assets.cap_reader_pool(8);
            if is_scene_state_uncertain(&err) {
                return err;
            }
            if let Err(status) = self.check_dynamic_device_status() {
                err.context(status)
            } else {
                err
            }
        })
    }

    pub fn begin_dynamic_transaction(&self) -> DynamicSceneTransaction {
        DynamicSceneTransaction::new(self)
    }

    pub fn begin_drag_owners(&mut self, owners: &[OwnerTag]) {
        tier1::apply_begin_drag(self, owners);
    }

    pub fn end_drag_owners(&mut self, owners: &[OwnerTag]) {
        tier1::apply_end_drag(self, owners);
    }

    pub fn set_owner_transform(&mut self, owner: OwnerTag, new_world: Mat4, teleport: bool) {
        tier1::apply_set_transform(self, owner, new_world, teleport);
    }

    pub fn set_owner_transforms_batch(&mut self, updates: &[(OwnerTag, Mat4, bool)]) {
        tier1::apply_set_transforms_batch(self, updates);
    }

    pub fn set_owner_hidden(&mut self, owner: OwnerTag, hidden: bool) {
        tier1::apply_set_hidden(self, owner, hidden);
    }

    pub fn set_owner_vfx_disabled(&mut self, owner: OwnerTag, vfx_disabled: bool) {
        tier1::apply_set_vfx_disabled(self, owner, vfx_disabled);
    }

    pub fn set_owner_stain(&mut self, assets: &GameAssets, owner: OwnerTag, stain: u8) {
        tier1::apply_set_stain(self, assets, owner, stain);
    }

    pub fn remove_owner(&mut self, owner: OwnerTag) -> bool {
        splice::remove_owner(self, owner)
    }

    pub fn remove_owners_batch(&mut self, owners: &[OwnerTag]) -> usize {
        splice::remove_owners_batch(self, owners)
    }

    pub fn replace_scene(&mut self, assets: &mut GameAssets, scene: Scene) -> Result<()> {
        let result = splice::replace_scene(self, assets, scene);
        self.finish_dynamic_edit(assets, result)
    }

    pub fn dynamic_scene_caches_mut(
        &mut self,
    ) -> Option<(&LightClipTable, &mut HashMap<String, MdlQuickMeta>)> {
        let rt = self.scene_gpu.dynamic_scene.as_mut()?;
        Some((&rt.light_clips, &mut rt.mdl_meta_cache))
    }

    pub fn take_mdl_meta_cache(&mut self) -> HashMap<String, MdlQuickMeta> {
        self.scene_gpu
            .dynamic_scene
            .as_mut()
            .map(|rt| std::mem::take(&mut rt.mdl_meta_cache))
            .unwrap_or_default()
    }

    pub fn restore_mdl_meta_cache(&mut self, cache: HashMap<String, MdlQuickMeta>) {
        if let Some(rt) = self.scene_gpu.dynamic_scene.as_mut()
            && rt.mdl_meta_cache.is_empty()
        {
            rt.mdl_meta_cache = cache;
        }
    }

    pub fn collect_pickable_batch_instances(
        &self,
        include_owner: impl Fn(OwnerTag) -> bool,
        aabb_hit: impl Fn(Vec3, Vec3) -> bool,
        mut emit: impl FnMut(PickableInstanceRef<'_>),
    ) {
        let Some(rt) = self.scene_gpu.dynamic_scene.as_ref() else {
            return;
        };
        for (bi, batch) in self.scene_gpu.batches.iter().enumerate() {
            if batch.is_lightshaft || batch.instances.is_empty() {
                continue;
            }
            if !batch.any_always_visible && !aabb_hit(batch.batch_aabb_min, batch.batch_aabb_max) {
                continue;
            }
            let Some(Some(meta)) = rt.index.batch_meta.get(bi) else {
                continue;
            };
            let mdl_path = meta.key.mdl_path.as_str();
            let mesh_idx = meta.key.mesh_idx;
            let batch_occludes = !batch.is_transparent && !batch.is_water && !batch.is_decal;
            for inst in &batch.instances {
                if !inst.visible || !include_owner(inst.owner) {
                    continue;
                }
                if !aabb_hit(inst.aabb_min, inst.aabb_max) {
                    continue;
                }
                emit(PickableInstanceRef {
                    owner: inst.owner,
                    mdl_path,
                    mesh_idx,
                    world: inst.world,
                    inv_world: safe_inverse(inst.world),
                    aabb_min: inst.aabb_min,
                    aabb_max: inst.aabb_max,
                    two_sided: batch.two_sided,
                    batch_occludes,
                });
            }
        }
    }

    pub fn for_each_placeholder_owner(&self, mut emit: impl FnMut(OwnerTag, Mat4, (Vec3, Vec3))) {
        let Some(rt) = self.scene_gpu.dynamic_scene.as_ref() else {
            return;
        };
        for (&owner, handle) in &rt.index.handles {
            if !handle.is_placeholder() || handle.editor_hidden {
                continue;
            }
            emit(owner, handle.owner_world, handle.world_aabb);
        }
    }

    pub fn for_each_visible_owner_bounds(
        &self,
        mut emit: impl FnMut(OwnerTag, Mat4, (Vec3, Vec3)),
    ) {
        let Some(rt) = self.scene_gpu.dynamic_scene.as_ref() else {
            return;
        };
        for (&owner, handle) in &rt.index.handles {
            if handle.editor_hidden || !handle.has_valid_bounds() {
                continue;
            }
            emit(owner, handle.owner_world, handle.world_aabb);
        }
    }

    /// Filters screen-space marquee candidate owners against the rendered Reverse-Z depth buffer.
    /// Returns `Some(flags)` when a matching depth frame exists (or empty bounds yield all-false),
    /// and `None` when callers should fall back to CPU frustum selection.
    pub fn filter_marquee_visible_owners(
        &mut self,
        view_proj: Mat4,
        rect_min_px: [f32; 2],
        rect_max_px: [f32; 2],
        viewport_size: [f32; 2],
        show_furniture: bool,
        candidates: &[OwnerTag],
    ) -> Option<Vec<bool>> {
        if candidates.is_empty() {
            return Some(Vec::new());
        }
        let (view, proj) = self
            .history
            .matching_depth_view_and_proj(view_proj, show_furniture)?;
        let full_size = [self.gpu.targets.width, self.gpu.targets.height];
        let Some(bounds) =
            marquee_gpu::marquee_pixel_bounds(rect_min_px, rect_max_px, viewport_size, full_size)
        else {
            return Some(vec![false; candidates.len()]);
        };
        let rt = self.scene_gpu.dynamic_scene.as_mut()?;
        if rt.marquee_gpu.is_none() {
            match marquee_gpu::MarqueeGpuPicker::new(&self.gpu.device) {
                Ok(picker) => rt.marquee_gpu = Some(picker),
                Err(_) => {
                    tracing::warn!(
                        target: "mirage_prism::renderer::d3d11",
                        operation = "marquee_gpu_init",
                        "Falling back to frustum marquee selection"
                    );
                    return None;
                }
            }
        }
        let picker = rt.marquee_gpu.as_mut()?;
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
            candidates,
            &rt.index.handles,
            &self.scene_gpu.batches,
            self.scene_gpu.characters.as_mut(),
        ) {
            Ok(flags) if flags.len() == candidates.len() => Some(flags),
            Ok(_) => None,
            Err(_) => {
                tracing::warn!(
                    target: "mirage_prism::renderer::d3d11",
                    operation = "marquee_gpu_filter",
                    "GPU marquee visibility pass failed; falling back to frustum selection"
                );
                None
            }
        }
    }
}
