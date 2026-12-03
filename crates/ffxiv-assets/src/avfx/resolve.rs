use super::{AvfxBinder, AvfxEmitterParams, AvfxParticleDesc, ColorInheritance, ParentColorSource};
use glam::{EulerRot, Mat4, Vec3};

#[derive(Clone, Copy)]
pub(super) struct EmitItemLink {
    pub(super) enabled: bool,
    pub(super) target_idx: usize,
    pub(super) count: u8,
    pub(super) color_inheritance: ColorInheritance,
    pub(super) spawn_on_start: bool,
    pub(super) override_life: Option<f32>,
    pub(super) override_variation: u32,
    pub(super) start_frame: f32,
    pub(super) create_prob: f32,
}

#[derive(Clone, Copy)]
pub(super) struct EmitTransform {
    pub(super) pos: [f32; 3],
    pub(super) rot: [f32; 3],
    pub(super) scale: [f32; 3],
}

pub(super) struct ParsedEmit {
    pub(super) params: AvfxEmitterParams,
    pub(super) static_tf: EmitTransform,
    pub(super) ptcl_links: Vec<EmitItemLink>,
    pub(super) emit_links: Vec<EmitItemLink>,
}

impl EmitTransform {
    fn matrix(self) -> Mat4 {
        Mat4::from_translation(Vec3::from(self.pos))
            * Mat4::from_euler(EulerRot::YXZ, self.rot[1], self.rot[0], self.rot[2])
            * Mat4::from_scale(Vec3::from(self.scale))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct TimelineRoot {
    pub(super) emit_idx: usize,
    pub(super) binder: Option<usize>,
    pub(super) timeline_mask: u32,
    pub(super) start_frame: i32,
    pub(super) end_frame: Option<i32>,
}

#[derive(Clone)]
struct ParentSpawnDriver {
    emit: AvfxEmitterParams,
    count: u8,
    create_prob: f32,
}

#[derive(Clone)]
struct Parent {
    colors: Vec<ParentColorSource>,
    world: Mat4,
    start: f32,
    life: Option<f32>,
    variation: u32,
    binder: Option<usize>,
    timeline_mask: u32,
    timeline_start_frame: f32,
    timeline_end_frame: Option<f32>,
    spawn_driver: Option<ParentSpawnDriver>,
}

impl Parent {
    fn colors_for(
        &self,
        emitter: &AvfxEmitterParams,
        mode: ColorInheritance,
    ) -> Vec<ParentColorSource> {
        if mode == ColorInheritance::None {
            return Vec::new();
        }
        let mut colors = Vec::with_capacity(self.colors.len() + 1);
        colors.push(ParentColorSource {
            mode,
            color: emitter.color.clone(),
            start: self.start,
            loop_start: emitter.loop_start,
            loop_end: emitter.loop_end,
        });
        colors.extend_from_slice(&self.colors);
        colors
    }
}

struct Resolver<'a> {
    definitions: &'a [Option<AvfxParticleDesc>],
    emits: &'a [ParsedEmit],
    binders: &'a [AvfxBinder],
    first: Vec<Option<AvfxParticleDesc>>,
    extra: Vec<AvfxParticleDesc>,
}

impl Resolver<'_> {
    fn walk(&mut self, node: usize, parent: Parent, path: &mut Vec<usize>) {
        if path.len() > 4 || path.contains(&node) {
            return;
        }
        let e = &self.emits[node];
        path.push(node);
        for link in e.ptcl_links.iter().filter(|l| l.enabled) {
            let Some(Some(def)) = self.definitions.get(link.target_idx) else {
                continue;
            };
            let mut instance = def.clone();
            instance.resolved.emit_parent = parent.world;
            instance.resolved.emit_offset = e.static_tf.pos;
            instance.resolved.emit_rot = e.static_tf.rot;
            instance.resolved.emit_scale = e.static_tf.scale;
            instance.resolved.parent_colors = parent.colors_for(&e.params, link.color_inheritance);
            instance.resolved.emit_override_life = link.override_life.or(parent.life);
            instance.resolved.emit_override_variation = if link.override_life.is_some() {
                link.override_variation
            } else {
                parent.variation
            };
            instance.resolved.initial_age_frames = link.start_frame;
            instance.resolved.binder_index = parent.binder;
            instance.resolved.binder_offset = parent
                .binder
                .and_then(|i| self.binders.get(i))
                .map_or([0.0; 3], |b| b.position);
            instance.resolved.timeline_mask = parent.timeline_mask;
            let eff_life = instance
                .resolved
                .emit_override_life
                .unwrap_or(def.curves.life_frames);
            let non_looping_finite =
                eff_life >= 0.0 && def.curves.loop_end_frames <= def.curves.loop_start_frames;
            // Flatten continuous parent emitter -> immediate finite child emitter burst chains
            // (e.g. Message Book Stand sparkles) so the simulation keeps re-spawning them.
            if let Some(driver) = parent
                .spawn_driver
                .as_ref()
                .filter(|_| link.spawn_on_start && def.simple.is_none() && non_looping_finite)
            {
                instance.resolved.emit = driver.emit.clone();
                instance.resolved.emit.start_frame = parent.start + link.start_frame;
                instance.resolved.emit.create_prob =
                    (driver.create_prob * link.create_prob / 100.0).clamp(0.0, 100.0);
                instance.resolved.spawn_on_start = false;
                instance.resolved.emit_count = driver.count.saturating_mul(link.count.max(1));
            } else {
                instance.resolved.emit = e.params.clone();
                instance.resolved.emit.start_frame = parent.start + link.start_frame;
                instance.resolved.emit.create_prob = link.create_prob;
                instance.resolved.spawn_on_start = link.spawn_on_start;
                instance.resolved.emit_count = link.count;
            }
            instance.resolved.emit.timeline_start_frame = parent.timeline_start_frame;
            instance.resolved.emit.timeline_end_frame = parent.timeline_end_frame;
            if self.first[link.target_idx].is_none() {
                self.first[link.target_idx] = Some(instance);
            } else {
                self.extra.push(instance);
            }
        }
        let world = parent.world * e.static_tf.matrix();
        let parent_continuous = !e.params.create_interval.keys.is_empty();
        for link in e
            .emit_links
            .iter()
            .filter(|l| l.enabled && l.target_idx < self.emits.len())
        {
            let spawn_driver = if parent_continuous && !link.spawn_on_start {
                Some(ParentSpawnDriver {
                    emit: e.params.clone(),
                    count: link.count.max(1),
                    create_prob: link.create_prob,
                })
            } else {
                parent.spawn_driver.clone()
            };
            self.walk(
                link.target_idx,
                Parent {
                    colors: parent.colors_for(&e.params, link.color_inheritance),
                    world,
                    start: parent.start + link.start_frame,
                    life: link.override_life.or(parent.life),
                    variation: if link.override_life.is_some() {
                        link.override_variation
                    } else {
                        parent.variation
                    },
                    binder: parent.binder,
                    timeline_mask: parent.timeline_mask,
                    timeline_start_frame: parent.timeline_start_frame,
                    timeline_end_frame: parent.timeline_end_frame,
                    spawn_driver,
                },
                path,
            );
        }
        path.pop();
    }
}

/// Keep the original order for the first instance of each definition. Extra owners
/// follow in root/child/direct-link order, preserving existing single-owner seeds.
pub(super) fn resolve_particle_instances(
    definitions: &[Option<AvfxParticleDesc>],
    emits: &[ParsedEmit],
    timeline_roots: &[TimelineRoot],
    binders: &[AvfxBinder],
) -> Vec<AvfxParticleDesc> {
    let mut is_child = vec![false; emits.len()];
    let mut linked = vec![false; definitions.len()];
    for e in emits {
        for link in &e.emit_links {
            if let Some(flag) = is_child.get_mut(link.target_idx) {
                *flag = true;
            }
        }
        for link in &e.ptcl_links {
            if let Some(flag) = linked.get_mut(link.target_idx) {
                *flag = true;
            }
        }
    }
    let mut roots = timeline_roots.to_owned();
    for (node, child) in is_child.into_iter().enumerate() {
        if !child && !roots.iter().any(|r| r.emit_idx == node) {
            roots.push(TimelineRoot {
                emit_idx: node,
                binder: None,
                timeline_mask: 0,
                start_frame: 0,
                end_frame: None,
            });
        }
    }
    roots.sort_unstable();
    roots.dedup();
    let mut resolver = Resolver {
        definitions,
        emits,
        binders,
        first: vec![None; definitions.len()],
        extra: Vec::new(),
    };
    for &root in &roots {
        if root.emit_idx < emits.len() {
            resolver.walk(
                root.emit_idx,
                Parent {
                    colors: Vec::new(),
                    world: Mat4::IDENTITY,
                    start: 0.,
                    life: None,
                    variation: 0,
                    binder: root.binder,
                    timeline_mask: root.timeline_mask,
                    timeline_start_frame: root.start_frame.max(0) as f32,
                    timeline_end_frame: root.end_frame.map(|v| v as f32),
                    spawn_driver: None,
                },
                &mut Vec::new(),
            );
        }
    }
    for (i, def) in definitions.iter().enumerate() {
        if !linked[i] {
            resolver.first[i] = def.clone();
        }
    }
    resolver
        .first
        .into_iter()
        .flatten()
        .chain(resolver.extra)
        .collect()
}

#[cfg(test)]
mod tests;
