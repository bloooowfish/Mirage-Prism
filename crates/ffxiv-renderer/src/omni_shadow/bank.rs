use super::refresh::RefreshQueue;
use super::selection::{
    DEFAULT_MAX_DYNAMIC_LOCAL_SHADOWS, RankHysteresis, assign_ranked_preserving_fading,
    light_includes_furniture_casters, meets_retail_shadow_intensity_cutoff,
    rank_visible_shadow_candidates_into, select_dynamic_shadow_slots,
};
use super::submission::ShadowWriter;
use super::*;
use crate::renderer::culling::dist_sq_point_to_aabb;
use crate::renderer::culling::light_volume::LocalLightGeomCache;
use anyhow::Context;

type Bounds = (Vec3, Vec3);

#[derive(Default)]
pub struct ShadowChanges {
    pub lights: Vec<usize>,
    casters: Vec<(Option<u32>, Bounds)>,
    static_retire: Vec<(Option<u32>, Bounds)>,
}

impl ShadowChanges {
    pub fn clear(&mut self) {
        self.lights.clear();
        self.casters.clear();
        self.static_retire.clear();
    }

    pub fn caster(
        &mut self,
        owner: Option<u32>,
        previous: Option<Bounds>,
        current: Option<Bounds>,
    ) {
        self.casters.extend(
            previous
                .into_iter()
                .chain(current)
                .map(|bounds| (owner, bounds)),
        );
    }

    pub fn retire_static_caster(&mut self, owner: Option<u32>, bounds: Bounds) {
        self.static_retire.push((owner, bounds));
    }

    /// Moves the caster changes recorded in `other` after this one's, in order. `other` keeps
    /// its allocation.
    pub(crate) fn append_casters(&mut self, other: &mut ShadowChanges) {
        self.casters.append(&mut other.casters);
    }

    #[cfg(any(test, feature = "test-hooks"))]
    fn list_affects_light(list: &[(Option<u32>, Bounds)], light: &SceneLight) -> bool {
        let (_, far) = compute_shadow_near_far(light);
        // The far corners of a square orthographic frustum extend beyond its depth.
        let radius_sq = if light.shape == SceneLightShape::Flat {
            let half = plane_shadow_half_extent(light.plane_extents, light.spot_cone_falloff_deg);
            far * far + 2.0 * half * half
        } else {
            far * far
        };
        list.iter().any(|&(owner, (low, high))| {
            !should_exclude_self_shadow(light.owner_furniture_id, owner)
                && dist_sq_point_to_aabb(light.position, low, high) <= radius_sq
        })
    }

    #[cfg(any(test, feature = "test-hooks"))]
    pub fn affects(&self, index: usize, light: &SceneLight) -> bool {
        if self.lights.contains(&index) {
            return true;
        }
        Self::list_affects_light(&self.casters, light)
    }

    #[cfg(any(test, feature = "test-hooks"))]
    pub fn static_retire_affects(&self, light: &SceneLight) -> bool {
        Self::list_affects_light(&self.static_retire, light)
    }

    #[cfg(any(test, feature = "test-hooks"))]
    pub fn static_retire_count(&self) -> usize {
        self.static_retire.len()
    }

    fn bounds_list_affects_baked(list: &[(Option<u32>, Bounds)], entry: &BakedLocalShadow) -> bool {
        if list.is_empty() {
            return false;
        }
        let radius_sq = if entry.kind == BakedShadowKind::Plane {
            let [hx, hy] = entry.plane_half_extents;
            entry.far * entry.far + hx * hx + hy * hy
        } else {
            entry.far * entry.far
        };
        let face_count = if entry.kind == BakedShadowKind::Omni {
            4
        } else {
            1
        };
        list.iter().any(|&(owner, (low, high))| {
            !should_exclude_self_shadow(entry.owner_furniture_id, owner)
                && dist_sq_point_to_aabb(entry.light_pos, low, high) <= radius_sq
                && entry.face_frustums[..face_count]
                    .iter()
                    .any(|f| f.intersects_aabb(low, high))
        })
    }

    fn affects_baked(&self, entry: &BakedLocalShadow) -> bool {
        if self.lights.contains(&entry.light_idx) {
            return true;
        }
        Self::bounds_list_affects_baked(&self.casters, entry)
    }

    fn static_retire_affects_baked(&self, entry: &BakedLocalShadow) -> bool {
        Self::bounds_list_affects_baked(&self.static_retire, entry)
    }
}

pub struct ShadowScene<'a> {
    pub lights: &'a [SceneLight],
    pub changes: &'a ShadowChanges,
    pub env: &'a EvaluatedEnv,
    pub camera: Vec3,
    pub show_furniture: bool,
    pub hour: f32,
    pub dt: f32,
    pub synthetic: bool,
}

#[derive(Clone, Copy)]
struct Assignment {
    light: usize,
    tier: Option<usize>,
    selected: bool,
    include_furniture_casters: bool,
    fade: f32,
}

struct StaticShadowBase {
    target: ShadowTexture,
    spec: TargetSpec,
    light_idx: usize,
    show_furniture: bool,
    include_furniture_casters: bool,
    light_pos: Vec3,
    light_dir: Vec3,
}

impl StaticShadowBase {
    fn matches(&self, entry: &BakedLocalShadow, spec: TargetSpec, show_furniture: bool) -> bool {
        self.spec == spec
            && self.light_idx == entry.light_idx
            && self.show_furniture == show_furniture
            && self.include_furniture_casters == entry.include_furniture_casters
            && self.light_pos.abs_diff_eq(entry.light_pos, 1e-5)
            && self.light_dir.abs_diff_eq(entry.light_dir, 1e-5)
    }
}

#[derive(Default)]
struct Slot {
    assignment: Option<Assignment>,
    ready: Option<BakedLocalShadow>,
    static_base: Option<StaticShadowBase>,
    needs_full_bake: bool,
    caster_dirty: bool,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
struct TargetSpec(BakedShadowKind, u32);

impl TargetSpec {
    fn of(entry: &BakedLocalShadow) -> Self {
        Self(entry.kind, entry.resolution[0] as u32)
    }

    fn for_light(light: &SceneLight, tier: Option<usize>, resolution: ShadowResolution) -> Self {
        let size = if tier.is_some() {
            resolution.local_primary_size()
        } else {
            resolution.local_secondary_size()
        };
        let kind = match light.shape {
            SceneLightShape::Point | SceneLightShape::Line => BakedShadowKind::Omni,
            SceneLightShape::Spot => BakedShadowKind::Spot,
            SceneLightShape::Flat => BakedShadowKind::Plane,
        };
        Self(kind, size)
    }
}

pub struct OmniShadowBank {
    pub index_cube_srv: ID3D11ShaderResourceView,
    slots: [Slot; MAX_OMNI_SHADOWS],
    published: Vec<Option<usize>>,
    spare: Vec<(TargetSpec, ShadowTexture)>,
    refresh: RefreshQueue,
    layout: [Option<(usize, usize)>; MAX_OMNI_SHADOWS],
    has_deferred_candidates: bool,
    shadow_softness: ShadowSoftness,
    shadow_resolution: ShadowResolution,
    max_dynamic_shadows: usize,
    last_softness: Option<ShadowSoftness>,
    last_resolution: Option<ShadowResolution>,
    last_max_dynamic: Option<usize>,
    last_camera: Option<Vec3>,
    last_furniture: Option<bool>,
    last_plane_hour: Option<f32>,
    last_plane_day: Option<bool>,
    revision: u64,
    indices: Vec<usize>,
    rank_candidates_scratch: Vec<(usize, f32)>,
    ranked_scratch: Vec<usize>,
    pub(crate) light_cache: LocalLightGeomCache,
    #[cfg(any(test, feature = "test-hooks"))]
    last_bake_count: usize,
}

impl OmniShadowBank {
    pub fn new(index_cube_srv: ID3D11ShaderResourceView) -> Self {
        Self {
            index_cube_srv,
            slots: std::array::from_fn(|_| Slot::default()),
            published: Vec::new(),
            spare: Vec::new(),
            refresh: Default::default(),
            layout: [None; MAX_OMNI_SHADOWS],
            has_deferred_candidates: false,
            shadow_softness: ShadowSoftness::Strong,
            shadow_resolution: ShadowResolution::High,
            max_dynamic_shadows: DEFAULT_MAX_DYNAMIC_LOCAL_SHADOWS,
            last_softness: None,
            last_resolution: None,
            last_max_dynamic: None,
            last_camera: None,
            last_furniture: None,
            last_plane_hour: None,
            last_plane_day: None,
            revision: 0,
            indices: Vec::new(),
            rank_candidates_scratch: Vec::with_capacity(MAX_OMNI_SHADOWS * 2),
            ranked_scratch: Vec::with_capacity(MAX_OMNI_SHADOWS),
            light_cache: LocalLightGeomCache::default(),
            #[cfg(any(test, feature = "test-hooks"))]
            last_bake_count: 0,
        }
    }

    pub fn set_quality(
        &mut self,
        softness: ShadowSoftness,
        resolution: ShadowResolution,
        max_dynamic_shadows: usize,
    ) {
        self.shadow_softness = softness;
        self.shadow_resolution = resolution;
        self.max_dynamic_shadows = max_dynamic_shadows;
    }

    pub fn suspend(&mut self) {
        // Moving casters may cross and leave a map while shadows are disabled.
        self.last_furniture = None;
    }

    pub fn evict_light(&mut self, light_idx: usize) {
        if let Some(slot) = self.published.get_mut(light_idx) {
            *slot = None;
        }
        for i in 0..MAX_OMNI_SHADOWS {
            let matches_assignment = self.slots[i]
                .assignment
                .is_some_and(|a| a.light == light_idx);
            let matches_ready = self.slots[i]
                .ready
                .as_ref()
                .is_some_and(|r| r.light_idx == light_idx);
            if matches_assignment || matches_ready {
                self.refresh.cancel(i);
                self.slots[i].assignment = None;
                self.retire_map(i);
                self.layout[i] = None;
                self.has_deferred_candidates = true;
            }
        }
    }

    pub fn reset_all(&mut self) {
        for i in 0..MAX_OMNI_SHADOWS {
            self.refresh.cancel(i);
            self.slots[i].assignment = None;
            self.retire_map(i);
            self.layout[i] = None;
        }
        self.published.clear();
        self.has_deferred_candidates = false;
        self.last_camera = None;
        self.last_furniture = None;
        self.last_plane_hour = None;
        self.last_plane_day = None;
        self.light_cache.invalidate();
    }

    pub fn get_for_light(&self, owner: usize) -> Option<&BakedLocalShadow> {
        let slot = self.published.get(owner).copied().flatten()?;
        self.slots[slot]
            .ready
            .as_ref()
            .filter(|entry| entry.light_idx == owner)
    }

    fn build_fading_locks(
        &self,
        scene: &ShadowScene<'_>,
        ranked: &[usize],
        allow_fade_out: bool,
    ) -> [bool; MAX_OMNI_SHADOWS] {
        let mut locks = [false; MAX_OMNI_SHADOWS];
        if !allow_fade_out {
            return locks;
        }
        for (i, slot) in self.slots.iter().enumerate() {
            let Some(a) = slot.assignment else {
                continue;
            };
            if a.fade >= 1.0
                || ranked.contains(&a.light)
                || slot.ready.as_ref().is_none_or(|r| r.light_idx != a.light)
            {
                continue;
            }
            if scene.lights.get(a.light).is_some_and(|l| {
                l.visible
                    && l.bg_shadow_enabled
                    && meets_retail_shadow_intensity_cutoff(l)
                    && (!l.from_furniture || scene.show_furniture)
                    && !is_dormant_window_light(l, scene.env)
            }) {
                locks[i] = true;
            }
        }
        locks
    }

    pub fn update(&mut self, scene: ShadowScene<'_>, pass: &mut impl ShadowWriter) -> Result<()> {
        let quality_changed = self.last_softness != Some(self.shadow_softness)
            || self.last_resolution != Some(self.shadow_resolution);
        let limit_changed = self.last_max_dynamic != Some(self.max_dynamic_shadows);
        let full = self.last_furniture != Some(scene.show_furniture) || quality_changed;
        let first = self.last_camera.is_none();
        let plane_due = self
            .last_plane_hour
            .is_none_or(|h| (h - scene.hour).abs() >= 0.20)
            || self.last_plane_day != Some(scene.env.is_day);
        let has_fading_out = self
            .slots
            .iter()
            .any(|s| s.assignment.is_some_and(|a| !a.selected));
        self.revision = self.revision.wrapping_add(1);
        if full
            || limit_changed
            || plane_due
            || self.last_camera != Some(scene.camera)
            || !scene.changes.lights.is_empty()
            || self.has_deferred_candidates
            || has_fading_out
        {
            let camera_jumped = self
                .last_camera
                .is_none_or(|prev| prev.distance_squared(scene.camera) > 2.5 * 2.5);
            let allow_fade_out = !(full || scene.synthetic || camera_jumped);
            let mut active_owners = [None; MAX_OMNI_SHADOWS];
            let mut tier0_owners = [None; 4];
            let hysteresis = if !allow_fade_out {
                RankHysteresis::default()
            } else {
                let mut tier0_len = 0usize;
                for (idx, slot) in self.slots.iter().enumerate() {
                    if let Some(a) = slot.assignment.filter(|a| a.selected) {
                        active_owners[idx] = Some(a.light);
                        if a.tier.is_some() && tier0_len < tier0_owners.len() {
                            tier0_owners[tier0_len] = Some(a.light);
                            tier0_len += 1;
                        }
                    }
                }
                RankHysteresis {
                    prev_active: &active_owners,
                    prev_tier0: &tier0_owners,
                }
            };
            rank_visible_shadow_candidates_into(
                scene.lights,
                scene.camera,
                scene.show_furniture,
                &hysteresis,
                Some(scene.env),
                &mut self.rank_candidates_scratch,
                &mut self.ranked_scratch,
            );
            let owners = self.slots.each_ref().map(|s| s.assignment.map(|a| a.light));
            let fading_locks =
                self.build_fading_locks(&scene, &self.ranked_scratch, allow_fade_out);
            let (layout, deferred) =
                assign_ranked_preserving_fading(&self.ranked_scratch, &owners, &fading_locks);
            self.layout = layout;
            self.has_deferred_candidates = deferred;
        }
        self.assign(&scene, first, full, plane_due);
        let budget = if full || scene.synthetic {
            MAX_OMNI_SHADOWS
        } else {
            2
        };
        #[cfg(any(test, feature = "test-hooks"))]
        {
            self.last_bake_count = 0;
        }
        for _ in 0..budget {
            let Some((i, revision)) = self.refresh.next() else {
                break;
            };
            let assignment = self.slots[i].assignment.expect("queued slot has an owner");
            self.bake_slot(pass, i, assignment, &scene)
                .with_context(|| {
                    format!(
                        "Baking local shadow slot {i} for light {}",
                        assignment.light
                    )
                })?;
            self.refresh.completed(i, revision);
            #[cfg(any(test, feature = "test-hooks"))]
            {
                self.last_bake_count += 1;
            }
        }
        self.published.clear();
        self.published.resize(scene.lights.len(), None);
        for (slot, map) in self.slots.iter().enumerate() {
            if let Some(ready) = &map.ready
                && map.assignment.is_some_and(|a| ready.light_idx == a.light)
            {
                self.published[ready.light_idx] = Some(slot);
            }
        }
        if self.refresh.next().is_none() {
            self.spare.clear();
        }
        if plane_due {
            self.last_plane_hour = Some(scene.hour);
            self.last_plane_day = Some(scene.env.is_day);
        }
        self.last_furniture = Some(scene.show_furniture);
        self.last_softness = Some(self.shadow_softness);
        self.last_resolution = Some(self.shadow_resolution);
        self.last_max_dynamic = Some(self.max_dynamic_shadows);
        self.last_camera = Some(scene.camera);
        Ok(())
    }

    fn assign(&mut self, scene: &ShadowScene<'_>, first: bool, full: bool, plane_due: bool) {
        let dynamic_mask =
            select_dynamic_shadow_slots(&self.layout, scene.lights, self.max_dynamic_shadows);
        // Keep physical slots stable across rank changes. Only the top-four channel follows the rank.
        for (i, target) in self.layout.into_iter().enumerate() {
            let active = target.is_some();
            let mut a = match (target, self.slots[i].assignment) {
                (Some((light, rank)), Some(old)) if old.light == light => {
                    if !old.selected {
                        self.slots[i].needs_full_bake = true;
                        self.refresh.request(i, self.revision);
                    }
                    Assignment {
                        tier: (rank < 4).then_some(rank),
                        selected: true,
                        include_furniture_casters: light_includes_furniture_casters(
                            &scene.lights[light],
                            dynamic_mask[i],
                        ),
                        ..old
                    }
                }
                (Some((light, rank)), _) => {
                    self.retire_static_base(i);
                    self.slots[i].needs_full_bake = true;
                    self.slots[i].caster_dirty = false;
                    self.refresh.request(i, self.revision);
                    Assignment {
                        light,
                        tier: (rank < 4).then_some(rank),
                        selected: true,
                        include_furniture_casters: light_includes_furniture_casters(
                            &scene.lights[light],
                            dynamic_mask[i],
                        ),
                        fade: if first { 0.0 } else { 1.0 },
                    }
                }
                (None, Some(old)) => old,
                (None, None) => continue,
            };
            let l = &scene.lights[a.light];
            if !active {
                self.refresh.cancel(i);
                a.tier = None;
                a.selected = false;
                a.fade = step_shadow_fade(a.fade, false, scene.dt);
                if a.fade >= 1.0
                    || !l.visible
                    || !meets_retail_shadow_intensity_cutoff(l)
                    || (l.from_furniture && !scene.show_furniture)
                    || is_dormant_window_light(l, scene.env)
                {
                    self.slots[i].assignment = None;
                    self.retire_map(i);
                    continue;
                }
            }
            let spec = TargetSpec::for_light(l, a.tier, self.shadow_resolution);
            // Keep the last complete map and its metadata until replacement allocation succeeds.
            let same_light = self.slots[i]
                .ready
                .as_ref()
                .is_some_and(|entry| entry.light_idx == a.light);
            let matches = self.slots[i].ready.as_ref().is_some_and(|entry| {
                entry.light_idx == a.light
                    && (!active
                        || (spec == TargetSpec::of(entry)
                            && entry.include_furniture_casters == a.include_furniture_casters))
            });
            if active {
                let full_rebuild = !matches
                    || full
                    || (plane_due && l.shape == SceneLightShape::Flat)
                    || scene.changes.lights.contains(&a.light);
                if full_rebuild {
                    self.retire_static_base(i);
                    self.slots[i].needs_full_bake = true;
                    self.refresh.request(i, self.revision);
                } else {
                    self.check_active_slot_casters(i, l, scene);
                }
            }
            if let Some(ready) = self.slots[i].ready.as_mut().filter(|_| same_light) {
                if active {
                    a.fade = step_shadow_fade(a.fade, true, scene.dt);
                }
                ready.tier0_slot = a.tier;
                ready.fade = a.fade;
            }
            self.slots[i].assignment = Some(a);
        }
    }

    fn check_active_slot_casters(&mut self, i: usize, l: &SceneLight, scene: &ShadowScene<'_>) {
        if is_dormant_window_light(l, scene.env) {
            return;
        }
        let static_retired = self.slots[i]
            .ready
            .as_ref()
            .is_some_and(|entry| scene.changes.static_retire_affects_baked(entry));
        if static_retired {
            self.retire_static_base(i);
            self.slots[i].caster_dirty = true;
            self.refresh.request_deferred(i, self.revision);
            return;
        }
        let caster_hit = self.slots[i]
            .ready
            .as_ref()
            .is_some_and(|entry| scene.changes.affects_baked(entry));
        if caster_hit {
            self.slots[i].caster_dirty = true;
            self.refresh.request_deferred(i, self.revision);
        }
    }

    fn retire_static_base(&mut self, i: usize) {
        if let Some(base) = self.slots[i].static_base.take()
            && self.spare.len() < MAX_OMNI_SHADOWS
        {
            self.spare.push((base.spec, base.target));
        }
    }

    fn retire_map(&mut self, i: usize) {
        self.retire_static_base(i);
        self.slots[i].needs_full_bake = false;
        self.slots[i].caster_dirty = false;
        if let Some(map) = self.slots[i].ready.take()
            && self.spare.len() < MAX_OMNI_SHADOWS
        {
            self.spare.push((
                TargetSpec(map.kind, map.resolution[0] as u32),
                (map.dsv, map.srv),
            ));
        }
    }

    fn acquire_target(
        &mut self,
        pass: &impl ShadowWriter,
        spec: TargetSpec,
    ) -> Result<ShadowTexture> {
        if let Some(index) = self.spare.iter().position(|(s, _)| *s == spec) {
            Ok(self.spare.swap_remove(index).1)
        } else {
            pass.create_target(spec.1)
        }
    }

    fn bake_slot(
        &mut self,
        pass: &mut impl ShadowWriter,
        i: usize,
        a: Assignment,
        scene: &ShadowScene<'_>,
    ) -> Result<()> {
        let light = &scene.lights[a.light];
        let spec = TargetSpec::for_light(light, a.tier, self.shadow_resolution);
        let reusable = self.slots[i]
            .ready
            .as_ref()
            .is_some_and(|entry| TargetSpec::of(entry) == spec);
        let target = if reusable {
            // The first write invalidates the entire map, even when only one face was cleared.
            let entry = self.slots[i]
                .ready
                .take()
                .expect("checked compatible target");
            (entry.dsv, entry.srv)
        } else {
            self.acquire_target(pass, spec)?
        };
        let mut entry = match spec.0 {
            BakedShadowKind::Omni => create_omni_shadow_entry(
                target,
                a.light,
                light,
                a.tier,
                self.shadow_resolution,
                self.shadow_softness,
            ),
            BakedShadowKind::Spot => create_spot_shadow_entry(
                target,
                a.light,
                light,
                a.tier,
                self.shadow_resolution,
                self.shadow_softness,
            ),
            BakedShadowKind::Plane => create_plane_shadow_entry(
                target,
                a.light,
                light,
                a.tier,
                (self.shadow_resolution, self.shadow_softness),
                scene.env,
            ),
        };
        entry.fade = a.fade;
        entry.include_furniture_casters = a.include_furniture_casters;

        // A partially overwritten target remains private on error. The queue keeps its revision for retry.
        let use_static_cache = pass.supports_static_base()
            && self.slots[i].caster_dirty
            && !self.slots[i].needs_full_bake;
        if use_static_cache {
            let base_valid = self.slots[i]
                .static_base
                .as_ref()
                .is_some_and(|b| b.matches(&entry, spec, scene.show_furniture));
            if base_valid {
                let base = self.slots[i]
                    .static_base
                    .as_ref()
                    .expect("checked matching static shadow base");
                pass.bake_from_static_base(&entry, &base.target, &mut self.indices)?;
            } else {
                self.retire_static_base(i);
                let static_target = self.acquire_target(pass, spec)?;
                pass.bake_static_and_dynamic(&entry, &static_target, &mut self.indices)?;
                self.slots[i].static_base = Some(StaticShadowBase {
                    target: static_target,
                    spec,
                    light_idx: entry.light_idx,
                    show_furniture: scene.show_furniture,
                    include_furniture_casters: entry.include_furniture_casters,
                    light_pos: entry.light_pos,
                    light_dir: entry.light_dir,
                });
            }
        } else {
            pass.bake(&entry, &mut self.indices)?;
        }

        if let Some(old_map) = self.slots[i].ready.take()
            && self.spare.len() < MAX_OMNI_SHADOWS
        {
            self.spare.push((
                TargetSpec(old_map.kind, old_map.resolution[0] as u32),
                (old_map.dsv, old_map.srv),
            ));
        }
        self.slots[i].ready = Some(entry);
        self.slots[i].needs_full_bake = false;
        self.slots[i].caster_dirty = false;
        Ok(())
    }

    #[cfg(any(test, feature = "test-hooks"))]
    pub fn last_bake_count(&self) -> usize {
        self.last_bake_count
    }

    pub fn has_pending_refresh_or_fades(&self) -> bool {
        self.refresh.next().is_some()
            || self
                .slots
                .iter()
                .any(|s| s.assignment.is_some_and(|a| a.fade < 1.0))
    }

    #[cfg(any(test, feature = "test-hooks"))]
    pub fn has_pending_refresh(&self) -> bool {
        self.refresh.next().is_some()
    }

    #[cfg(any(test, feature = "test-hooks"))]
    pub fn ready_entries(&self) -> Vec<&BakedLocalShadow> {
        self.slots.iter().filter_map(|s| s.ready.as_ref()).collect()
    }

    #[cfg(any(test, feature = "test-hooks"))]
    pub fn selected_tier0_lights(&self) -> Vec<usize> {
        let mut out: Vec<usize> = self
            .slots
            .iter()
            .filter_map(|s| {
                s.assignment
                    .filter(|a| a.selected && a.tier.is_some())
                    .map(|a| a.light)
            })
            .collect();
        out.sort_unstable();
        out
    }

    #[cfg(any(test, feature = "test-hooks"))]
    pub fn selected_lights(&self) -> Vec<usize> {
        self.slots
            .iter()
            .filter_map(|s| s.assignment.filter(|a| a.selected).map(|a| a.light))
            .collect()
    }
}

#[cfg(any(test, feature = "test-hooks"))]
pub fn target_spec_for_light(
    light: &SceneLight,
    tier0_slot: Option<usize>,
) -> (BakedShadowKind, u32) {
    let spec = TargetSpec::for_light(light, tier0_slot, ShadowResolution::High);
    (spec.0, spec.1)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod rollback;
