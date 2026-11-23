use super::refresh::RefreshQueue;
use super::selection::{assign_ranked, rank_visible_shadow_candidates};
use super::submission::ShadowWriter;
use super::*;
use crate::renderer::culling::dist_sq_point_to_aabb;
use anyhow::Context;

type Bounds = (Vec3, Vec3);

#[derive(Default)]
pub(in crate::renderer) struct ShadowChanges {
    pub lights: Vec<usize>,
    casters: Vec<(Option<u32>, Bounds)>,
}

impl ShadowChanges {
    pub fn clear(&mut self) {
        self.lights.clear();
        self.casters.clear();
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

    fn affects(&self, index: usize, light: &SceneLight) -> bool {
        if self.lights.contains(&index) {
            return true;
        }
        let (_, far) = compute_shadow_near_far(light);
        // The far corners of a square orthographic frustum extend beyond its depth.
        let radius_sq = if light.shape == SceneLightShape::Flat {
            let half = plane_shadow_half_extent(light.plane_extents, light.spot_cone_falloff_deg);
            far * far + 2.0 * half * half
        } else {
            far * far
        };
        self.casters.iter().any(|&(owner, (low, high))| {
            !should_exclude_self_shadow(light.owner_furniture_id, owner)
                && dist_sq_point_to_aabb(light.position, low, high) <= radius_sq
        })
    }
}

pub(in crate::renderer) struct ShadowScene<'a> {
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
    fade: f32,
}

#[derive(Default)]
struct Slot {
    assignment: Option<Assignment>,
    ready: Option<BakedLocalShadow>,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
struct TargetSpec(BakedShadowKind, u32);

impl TargetSpec {
    fn of(entry: &BakedLocalShadow) -> Self {
        Self(entry.kind, entry.resolution[0] as u32)
    }

    fn for_light(light: &SceneLight, tier: Option<usize>) -> Self {
        match light.shape {
            SceneLightShape::Point | SceneLightShape::Line => Self(
                BakedShadowKind::Omni,
                if tier.is_some() {
                    OMNI_ATLAS_PRIMARY_SIZE
                } else {
                    OMNI_ATLAS_SECONDARY_SIZE
                },
            ),
            SceneLightShape::Spot => Self(BakedShadowKind::Spot, SPOT_SHADOW_SIZE),
            SceneLightShape::Flat => Self(BakedShadowKind::Plane, PLANE_SHADOW_SIZE),
        }
    }
}

pub(in crate::renderer) struct OmniShadowBank {
    pub index_cube_srv: ID3D11ShaderResourceView,
    slots: [Slot; MAX_OMNI_SHADOWS],
    published: Vec<Option<usize>>,
    spare: Vec<(TargetSpec, ShadowTexture)>,
    refresh: RefreshQueue,
    layout: [Option<(usize, usize)>; MAX_OMNI_SHADOWS],
    last_camera: Option<Vec3>,
    last_furniture: Option<bool>,
    last_plane_hour: Option<f32>,
    revision: u64,
    indices: Vec<usize>,
    #[cfg(test)]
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
            last_camera: None,
            last_furniture: None,
            last_plane_hour: None,
            revision: 0,
            indices: Vec::new(),
            #[cfg(test)]
            last_bake_count: 0,
        }
    }

    pub fn suspend(&mut self) {
        // Moving casters may cross and leave a map while shadows are disabled.
        self.last_furniture = None;
    }

    pub fn get_for_light(&self, owner: usize) -> Option<&BakedLocalShadow> {
        let slot = self.published.get(owner).copied().flatten()?;
        self.slots[slot]
            .ready
            .as_ref()
            .filter(|entry| entry.light_idx == owner)
    }

    pub fn update(&mut self, scene: ShadowScene<'_>, pass: &mut impl ShadowWriter) -> Result<()> {
        let full = self.last_furniture != Some(scene.show_furniture);
        let first = self.last_camera.is_none();
        self.revision = self.revision.wrapping_add(1);
        if full || self.last_camera != Some(scene.camera) || !scene.changes.lights.is_empty() {
            let ranked =
                rank_visible_shadow_candidates(scene.lights, scene.camera, scene.show_furniture);
            let owners = self.slots.each_ref().map(|s| s.assignment.map(|a| a.light));
            self.layout = assign_ranked(&ranked, &owners);
        }
        let plane_due = self
            .last_plane_hour
            .is_none_or(|h| (h - scene.hour).abs() >= 0.20);
        self.assign(&scene, first, full, plane_due);
        let budget = if full || scene.synthetic {
            MAX_OMNI_SHADOWS
        } else {
            2
        };
        #[cfg(test)]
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
            #[cfg(test)]
            {
                self.last_bake_count += 1;
            }
        }
        self.published.clear();
        self.published.resize(scene.lights.len(), None);
        for (slot, map) in self.slots.iter().enumerate() {
            if let Some(ready) = &map.ready
                && map
                    .assignment
                    .is_some_and(|a| ready.light_idx == a.light && ready.tier0_slot == a.tier)
            {
                self.published[ready.light_idx] = Some(slot);
            }
        }
        if self.refresh.next().is_none() {
            self.spare.clear();
        }
        if plane_due {
            self.last_plane_hour = Some(scene.hour);
        }
        self.last_furniture = Some(scene.show_furniture);
        self.last_camera = Some(scene.camera);
        Ok(())
    }

    fn assign(&mut self, scene: &ShadowScene<'_>, first: bool, full: bool, plane_due: bool) {
        // Keep physical slots stable across rank changes. Only the top-four channel follows the rank.
        for (i, target) in self.layout.into_iter().enumerate() {
            let active = target.is_some();
            let mut a = match (target, self.slots[i].assignment) {
                (Some((light, rank)), Some(old)) if old.light == light => {
                    if !old.selected {
                        self.refresh.request(i, self.revision);
                    }
                    Assignment {
                        tier: (rank < 4).then_some(rank),
                        selected: true,
                        ..old
                    }
                }
                (Some((light, rank)), _) => {
                    self.refresh.request(i, self.revision);
                    Assignment {
                        light,
                        tier: (rank < 4).then_some(rank),
                        selected: true,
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
                if a.fade >= 1.0 || !l.visible || (l.from_furniture && !scene.show_furniture) {
                    self.slots[i].assignment = None;
                    self.retire_map(i);
                    continue;
                }
            }
            let spec = TargetSpec::for_light(l, a.tier);
            // Keep the last complete map and its metadata until replacement allocation succeeds.
            let matches = self.slots[i].ready.as_ref().is_some_and(|entry| {
                entry.light_idx == a.light && (!active || spec == TargetSpec::of(entry))
            });
            if active
                && (!matches
                    || full
                    || (plane_due && l.shape == SceneLightShape::Flat)
                    || scene.changes.affects(a.light, l))
            {
                self.refresh.request(i, self.revision);
            }
            if let Some(ready) = self.slots[i].ready.as_mut().filter(|_| matches) {
                if active {
                    a.fade = step_shadow_fade(a.fade, true, scene.dt);
                }
                ready.tier0_slot = a.tier;
                ready.fade = a.fade;
            }
            self.slots[i].assignment = Some(a);
        }
    }

    fn retire_map(&mut self, i: usize) {
        if let Some(map) = self.slots[i].ready.take()
            && self.spare.len() < MAX_OMNI_SHADOWS
        {
            self.spare.push((
                TargetSpec(map.kind, map.resolution[0] as u32),
                (map.dsv, map.srv),
            ));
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
        let spec = TargetSpec::for_light(light, a.tier);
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
        } else if let Some(index) = self.spare.iter().position(|(s, _)| *s == spec) {
            self.spare.swap_remove(index).1
        } else {
            pass.create_target(spec.1)?
        };
        let mut entry = match spec.0 {
            BakedShadowKind::Omni => create_omni_shadow_entry(target, a.light, light, a.tier),
            BakedShadowKind::Spot => create_spot_shadow_entry(target, a.light, light, a.tier),
            BakedShadowKind::Plane => {
                create_plane_shadow_entry(target, a.light, light, a.tier, scene.env)
            }
        };
        entry.fade = a.fade;
        // A partially overwritten target remains private on error. The queue keeps its revision for retry.
        pass.bake(&entry, &mut self.indices)?;
        self.retire_map(i);
        self.slots[i].ready = Some(entry);
        Ok(())
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod rollback;
