use std::collections::HashMap;

use glam::{Mat4, Vec3};

use crate::renderer::culling::transform_aabb;
use crate::renderer::types::{BatchInstance, PreparedBatch};
use crate::scene::OwnerTag;
use crate::scene::character::CharacterActorHandle;

/// Canonical batch lookup key for live splicing without mutating existing batch shaders.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct BatchKey {
    pub mtrl_path: String,
    pub mdl_path: String,
    pub mesh_idx: usize,
    pub enable_dither: bool,
    pub movable: bool,
}

/// Sidecar metadata stored inside `DynamicSceneRuntime` (0 bytes in headless `PreparedBatch`).
#[derive(Clone, Debug)]
pub struct BatchMeta {
    pub key: BatchKey,
    pub is_bg_change_slot: bool,
    pub default_mtrl_path: String,
    pub texture_paths: Vec<String>,
}

/// Per-instance reverse-index entry belonging to an `OwnerTag`.
#[derive(Clone, Debug)]
pub struct InstanceRef {
    pub batch_idx: usize,
    pub inst_idx: usize,
    pub local_in_owner: Mat4,
    pub local_root_in_owner: Mat4,
    pub default_stain_linear: [f32; 3],
}

/// Per-light reverse-index entry belonging to an `OwnerTag`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LightRef {
    pub(crate) light_idx: usize,
    pub(crate) local_in_owner: Mat4,
    pub(crate) local_root_in_owner: Mat4,
}

/// All GPU handles owned by one dynamic scene owner.
#[derive(Clone, Debug)]
pub struct OwnerGpuHandle {
    pub(crate) owner_world: Mat4,
    pub instances: Vec<InstanceRef>,
    pub(crate) lights: Vec<LightRef>,
    pub(crate) character_handle: Option<CharacterActorHandle>,
    pub(crate) has_vfx: bool,
    pub local_aabb: (Vec3, Vec3),
    pub world_aabb: (Vec3, Vec3),
    pub(crate) editor_hidden: bool,
    pub(crate) vfx_disabled: bool,
    pub(crate) dragging: bool,
    pub placeholder_local_bounds: Option<(Vec3, Vec3)>,
    pub(crate) owner_furniture_id: Option<u32>,
}

impl OwnerGpuHandle {
    pub fn new(owner_world: Mat4, owner_furniture_id: Option<u32>) -> Self {
        Self {
            owner_world,
            instances: Vec::new(),
            lights: Vec::new(),
            character_handle: None,
            has_vfx: false,
            local_aabb: (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
            world_aabb: (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
            editor_hidden: false,
            vfx_disabled: false,
            dragging: false,
            placeholder_local_bounds: None,
            owner_furniture_id,
        }
    }

    pub(crate) fn is_placeholder(&self) -> bool {
        self.placeholder_local_bounds.is_some()
    }

    pub fn has_valid_bounds(&self) -> bool {
        valid_bounds(self.world_aabb)
    }

    pub fn has_valid_local_bounds(&self) -> bool {
        valid_bounds(self.local_aabb)
    }
}

fn valid_bounds(bounds: (Vec3, Vec3)) -> bool {
    bounds.0.is_finite() && bounds.1.is_finite() && bounds.0.x <= bounds.1.x
}

pub(crate) fn merge_bounds(a: (Vec3, Vec3), b: (Vec3, Vec3)) -> (Vec3, Vec3) {
    match (valid_bounds(a), valid_bounds(b)) {
        (true, true) => (a.0.min(b.0), a.1.max(b.1)),
        (true, false) => a,
        (false, true) => b,
        (false, false) => (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
    }
}

/// Pure CPU reverse-index maintaining O(1) back-pointers across dense `swap_remove`s,
/// stable batch slots, and tombstoned light slots.
pub struct DynamicHandleIndex {
    pub handles: HashMap<OwnerTag, OwnerGpuHandle>,
    pub(crate) batch_key_to_idx: HashMap<BatchKey, usize>,
    pub batch_meta: Vec<Option<BatchMeta>>,
    pub free_batch_slots: Vec<usize>,
    pub free_light_slots: Vec<usize>,
    pub(crate) scene_diag: f32,
    pub(crate) next_synth_owner_id: u32,
}

pub(crate) fn safe_inverse(m: Mat4) -> Mat4 {
    if m.determinant().abs() > 1e-8 {
        m.inverse()
    } else {
        Mat4::IDENTITY
    }
}

pub(crate) fn recompute_batch_bounds(batch: &mut PreparedBatch) {
    if batch.instances.is_empty() {
        batch.batch_aabb_min = Vec3::ZERO;
        batch.batch_aabb_max = Vec3::ZERO;
        batch.any_always_visible = false;
        batch.any_unbounded = false;
        return;
    }
    let mut bmin = Vec3::splat(f32::INFINITY);
    let mut bmax = Vec3::splat(f32::NEG_INFINITY);
    let mut any_always_visible = false;
    let mut any_unbounded = false;
    for inst in &batch.instances {
        if inst.always_visible || !inst.anim_chain.is_empty() {
            any_always_visible = true;
        }
        any_unbounded |= inst.always_visible;
        bmin = bmin.min(inst.aabb_min);
        bmax = bmax.max(inst.aabb_max);
    }
    if !bmin.is_finite() || !bmax.is_finite() {
        any_always_visible = true;
        any_unbounded = true;
        bmin = Vec3::splat(-10000.0);
        bmax = Vec3::splat(10000.0);
    }
    batch.batch_aabb_min = bmin;
    batch.batch_aabb_max = bmax;
    batch.any_always_visible = any_always_visible;
    batch.any_unbounded = any_unbounded;
}

pub fn recompute_handle_aabb(handle: &mut OwnerGpuHandle, batches: &[PreparedBatch]) {
    recompute_handle_bounds(handle, |bi, ii| {
        let batch = batches.get(bi)?;
        let inst = batch.instances.get(ii)?;
        Some((batch.is_lightshaft, inst))
    });
}

fn recompute_handle_bounds<'a>(
    handle: &mut OwnerGpuHandle,
    resolve_instance: impl Fn(usize, usize) -> Option<(bool, &'a BatchInstance)>,
) {
    if let Some((pmin, pmax)) = handle.placeholder_local_bounds {
        handle.local_aabb = (pmin, pmax);
        handle.world_aabb = transform_aabb(pmin, pmax, handle.owner_world, 0.0);
        return;
    }
    if handle.character_handle.is_some() && handle.instances.is_empty() {
        return;
    }
    let mut bmin = Vec3::splat(f32::INFINITY);
    let mut bmax = Vec3::splat(f32::NEG_INFINITY);
    let mut lmin_acc = Vec3::splat(f32::INFINITY);
    let mut lmax_acc = Vec3::splat(f32::NEG_INFINITY);
    let mut inv_owner: Option<Mat4> = None;
    for iref in &handle.instances {
        let Some((is_lightshaft, inst)) = resolve_instance(iref.batch_idx, iref.inst_idx) else {
            continue;
        };
        if is_lightshaft || !inst.base_visible || inst.always_visible {
            continue;
        }
        let Some((lmin, lmax)) = inst.local_bounds else {
            continue;
        };
        let (imin, imax) = transform_aabb(lmin, lmax, inst.world, 0.0);
        if imin.is_finite() && imax.is_finite() {
            bmin = bmin.min(imin);
            bmax = bmax.max(imax);
        }
        let inst_local = if inst.is_animated {
            let inv = *inv_owner.get_or_insert_with(|| safe_inverse(handle.owner_world));
            inv * inst.world
        } else {
            iref.local_in_owner
        };
        let (olmin, olmax) = transform_aabb(lmin, lmax, inst_local, 0.0);
        if olmin.is_finite() && olmax.is_finite() {
            lmin_acc = lmin_acc.min(olmin);
            lmax_acc = lmax_acc.max(olmax);
        }
    }
    handle.world_aabb = (bmin, bmax);
    handle.local_aabb = (lmin_acc, lmax_acc);
}

impl DynamicHandleIndex {
    pub fn new(scene_diag: f32) -> Self {
        Self {
            handles: HashMap::new(),
            batch_key_to_idx: HashMap::new(),
            batch_meta: Vec::new(),
            free_batch_slots: Vec::new(),
            free_light_slots: Vec::new(),
            scene_diag,
            next_synth_owner_id: 0x4000_0000,
        }
    }

    pub(crate) fn alloc_synth_owner_id(&mut self) -> u32 {
        let id = self.next_synth_owner_id;
        self.next_synth_owner_id = self.next_synth_owner_id.wrapping_add(1).max(0x4000_0000);
        id
    }

    /// Allocates a stable `batch_idx` from the free-list or appends a new slot.
    /// Returns `(batch_idx, reused_existing_slot)`.
    pub fn alloc_batch_slot(
        &mut self,
        meta: BatchMeta,
        current_batches_len: usize,
    ) -> (usize, bool) {
        let key = meta.key.clone();
        if let Some(slot) = self.free_batch_slots.pop() {
            if slot >= self.batch_meta.len() {
                self.batch_meta.resize(slot + 1, None);
            }
            self.batch_meta[slot] = Some(meta);
            self.batch_key_to_idx.insert(key, slot);
            (slot, true)
        } else {
            let slot = current_batches_len;
            if self.batch_meta.len() < slot {
                self.batch_meta.resize(slot, None);
            }
            self.batch_meta.push(Some(meta));
            self.batch_key_to_idx.insert(key, slot);
            (slot, false)
        }
    }

    /// Releases an emptied batch slot into the free-list without shifting any other `batch_idx`.
    pub fn release_batch_slot(&mut self, batch_idx: usize) {
        if let Some(meta) = self.batch_meta.get_mut(batch_idx).and_then(Option::take) {
            if self.batch_key_to_idx.get(&meta.key) == Some(&batch_idx) {
                self.batch_key_to_idx.remove(&meta.key);
            }
            if !self.free_batch_slots.contains(&batch_idx) {
                self.free_batch_slots.push(batch_idx);
            }
        }
    }

    /// Allocates a light slot from `free_light_slots` or appends a new live slot.
    /// Returns `(light_idx, reused_existing_slot)`.
    pub fn alloc_light_slot(&mut self, light_alive: &mut Vec<bool>) -> (usize, bool) {
        if let Some(slot) = self.free_light_slots.pop() {
            if slot >= light_alive.len() {
                light_alive.resize(slot + 1, false);
            }
            light_alive[slot] = true;
            (slot, true)
        } else {
            let slot = light_alive.len();
            light_alive.push(true);
            (slot, false)
        }
    }

    /// Tombstones a live light slot and returns `true` if it was alive and freed.
    pub fn tombstone_light_slot(&mut self, light_idx: usize, light_alive: &mut [bool]) -> bool {
        let Some(alive) = light_alive.get_mut(light_idx) else {
            return false;
        };
        if !*alive {
            return false;
        }
        *alive = false;
        self.free_light_slots.push(light_idx);
        true
    }

    /// Patches the owner's `InstanceRef` and `animated_batch_instances` entry in O(1)
    /// after `batch.instances.swap_remove(new_inst_idx)` moved `old_inst_idx -> new_inst_idx`.
    pub fn patch_swapped_instance(
        &mut self,
        batch_idx: usize,
        old_inst_idx: usize,
        new_inst_idx: usize,
        moved_owner: OwnerTag,
        moved_anim_slot: Option<usize>,
        animated_batch_instances: &mut [(usize, usize)],
    ) {
        if let Some(handle) = self.handles.get_mut(&moved_owner) {
            for iref in &mut handle.instances {
                if iref.batch_idx == batch_idx && iref.inst_idx == old_inst_idx {
                    iref.inst_idx = new_inst_idx;
                    break;
                }
            }
        }
        if let Some(anim_slot) = moved_anim_slot
            && let Some(entry) = animated_batch_instances.get_mut(anim_slot)
        {
            debug_assert_eq!(entry.0, batch_idx);
            entry.1 = new_inst_idx;
        }
    }

    /// Removes `inst_idx` from `batches[batch_idx].instances` using O(1) `swap_remove`,
    /// patching both `DynamicHandleIndex` and `animated_batch_instances` back-pointers.
    pub(crate) fn swap_remove_instance(
        &mut self,
        batch_idx: usize,
        inst_idx: usize,
        batches: &mut [PreparedBatch],
        animated_batch_instances: &mut Vec<(usize, usize)>,
        animated_batches: &mut Vec<usize>,
    ) -> Option<BatchInstance> {
        let inst_len = batches.get(batch_idx)?.instances.len();
        if inst_idx >= inst_len {
            return None;
        }
        if let Some(anim_slot) = batches[batch_idx].instances[inst_idx].anim_list_slot {
            animated_batch_instances.swap_remove(anim_slot);
            if let Some(&(moved_bi, moved_ii)) = animated_batch_instances.get(anim_slot) {
                batches[moved_bi].instances[moved_ii].anim_list_slot = Some(anim_slot);
            }
        }

        let last_idx = inst_len - 1;
        let removed = batches[batch_idx].instances.swap_remove(inst_idx);
        if inst_idx < last_idx {
            let moved_owner = batches[batch_idx].instances[inst_idx].owner;
            let moved_anim_slot = batches[batch_idx].instances[inst_idx].anim_list_slot;
            self.patch_swapped_instance(
                batch_idx,
                last_idx,
                inst_idx,
                moved_owner,
                moved_anim_slot,
                animated_batch_instances,
            );
        }

        if removed.anim_list_slot.is_some()
            && !batches[batch_idx]
                .instances
                .iter()
                .any(|inst| inst.anim_list_slot.is_some())
        {
            animated_batches.retain(|&bi| bi != batch_idx);
        }

        recompute_batch_bounds(&mut batches[batch_idx]);
        if batches[batch_idx].instances.is_empty() {
            self.release_batch_slot(batch_idx);
        }
        Some(removed)
    }

    /// Registers an initial scene's batches and lights into `DynamicHandleIndex`.
    pub(crate) fn populate_initial(
        &mut self,
        batches: &[PreparedBatch],
        batch_metas: Vec<BatchMeta>,
        default_stains: &[Vec<[f32; 3]>],
        scene_lights: &[crate::scene::SceneLight],
        owner_worlds: &HashMap<OwnerTag, Mat4>,
    ) {
        self.handles.clear();
        self.batch_key_to_idx.clear();
        self.batch_meta.clear();
        self.free_batch_slots.clear();
        self.free_light_slots.clear();

        let mut max_furn_id = 0u32;
        for (bi, meta) in batch_metas.into_iter().enumerate() {
            let key = meta.key.clone();
            self.batch_key_to_idx.insert(key, bi);
            self.batch_meta.push(Some(meta));

            let batch = &batches[bi];
            for (ii, inst) in batch.instances.iter().enumerate() {
                if let Some(fid) = inst.owner_furniture_id {
                    max_furn_id = max_furn_id.max(fid);
                }
                if inst.owner == OwnerTag::WORLD {
                    continue;
                }
                let owner_world = owner_worlds
                    .get(&inst.owner)
                    .copied()
                    .unwrap_or(Mat4::IDENTITY);
                let inv_owner = safe_inverse(owner_world);
                let default_stain = default_stains
                    .get(bi)
                    .and_then(|v| v.get(ii).copied())
                    .unwrap_or(inst.stain_linear);
                let handle = self
                    .handles
                    .entry(inst.owner)
                    .or_insert_with(|| OwnerGpuHandle::new(owner_world, inst.owner_furniture_id));
                if handle.owner_furniture_id.is_none() {
                    handle.owner_furniture_id = inst.owner_furniture_id;
                }
                handle.editor_hidden = inst.editor_hidden;
                handle.instances.push(InstanceRef {
                    batch_idx: bi,
                    inst_idx: ii,
                    local_in_owner: inv_owner * inst.world,
                    local_root_in_owner: inv_owner * inst.root_world,
                    default_stain_linear: default_stain,
                });
            }
        }

        for (li, light) in scene_lights.iter().enumerate() {
            if let Some(fid) = light.owner_furniture_id {
                max_furn_id = max_furn_id.max(fid);
            }
            if light.owner == OwnerTag::WORLD {
                continue;
            }
            let owner_world = owner_worlds
                .get(&light.owner)
                .copied()
                .unwrap_or(Mat4::IDENTITY);
            let inv_owner = safe_inverse(owner_world);
            let handle = self
                .handles
                .entry(light.owner)
                .or_insert_with(|| OwnerGpuHandle::new(owner_world, light.owner_furniture_id));
            if handle.owner_furniture_id.is_none() {
                handle.owner_furniture_id = light.owner_furniture_id;
            }
            handle.lights.push(LightRef {
                light_idx: li,
                local_in_owner: inv_owner * light.world,
                local_root_in_owner: inv_owner * light.root_world,
            });
        }

        for handle in self.handles.values_mut() {
            recompute_handle_aabb(handle, batches);
        }
        self.next_synth_owner_id = max_furn_id.saturating_add(1).max(0x4000_0000);
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::FRAC_PI_4;

    use glam::{Mat4, Quat, Vec3};

    use super::*;

    fn test_batch_instance(
        owner: OwnerTag,
        world: Mat4,
        local_bounds: (Vec3, Vec3),
    ) -> BatchInstance {
        BatchInstance {
            world,
            prev_world: world,
            root_world: world,
            stain_linear: [1.0, 1.0, 1.0],
            is_furniture: true,
            receives_room_brightness: true,
            owner_furniture_id: None,
            owner,
            is_chandelier: false,
            cast_dir_shadow: true,
            cast_omni_shadow: true,
            clip_distance: 0.0,
            emissive_enabled: false,
            base_emissive_enabled: false,
            object_behavior: None,
            shaft_light: None,
            obset_emissive_weight: 0.0,
            emissive_override: [0.0; 4],
            base_visible: true,
            editor_hidden: false,
            shadow_dynamic: false,
            visible: true,
            local_bounds: Some(local_bounds),
            aabb_min: Vec3::ZERO,
            aabb_max: Vec3::ZERO,
            always_visible: false,
            is_animated: false,
            anim_list_slot: None,
            anim_seed: 0,
            anim_chain: Vec::new(),
        }
    }

    #[test]
    fn quick_no_assets_recompute_handle_aabb_keeps_tight_local_bounds_under_rotation() {
        let owner = OwnerTag(42);
        let owner_world = Mat4::from_rotation_translation(
            Quat::from_rotation_y(FRAC_PI_4),
            Vec3::new(3.0, 0.5, -2.0),
        );
        let local_bounds = (Vec3::new(-1.0, 0.0, -0.2), Vec3::new(1.0, 1.0, 0.2));
        let inst = test_batch_instance(owner, owner_world, local_bounds);

        let mut handle = OwnerGpuHandle::new(owner_world, None);
        handle.instances.push(InstanceRef {
            batch_idx: 0,
            inst_idx: 0,
            local_in_owner: Mat4::IDENTITY,
            local_root_in_owner: Mat4::IDENTITY,
            default_stain_linear: [1.0, 1.0, 1.0],
        });

        recompute_handle_bounds(&mut handle, |_, _| Some((false, &inst)));

        assert!(handle.has_valid_local_bounds());
        assert!((handle.local_aabb.0 - local_bounds.0).length() < 1e-5);
        assert!((handle.local_aabb.1 - local_bounds.1).length() < 1e-5);

        let world_ext = handle.world_aabb.1 - handle.world_aabb.0;
        let expected_xz = std::f32::consts::FRAC_1_SQRT_2 * (2.0 + 0.4);
        assert!((world_ext.x - expected_xz).abs() < 1e-4);
        assert!((world_ext.z - expected_xz).abs() < 1e-4);
    }
}
