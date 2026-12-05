use super::*;
use crate::renderer::frame_parallel::{frame_thread_count, par_map_into};
use crate::renderer::types::BatchInstance;

pub(crate) fn collect_animated_indices_and_tag(
    batches: &mut [PreparedBatch],
    lights: &[SceneLight],
) -> (Vec<(usize, usize)>, Vec<usize>, Vec<usize>) {
    let mut animated_batch_instances = Vec::new();
    let mut animated_batches = Vec::new();
    for (bi, b) in batches.iter_mut().enumerate() {
        let mut batch_has_anim = false;
        for (ii, inst) in b.instances.iter_mut().enumerate() {
            if !inst.anim_chain.is_empty() || inst.object_behavior.is_some() {
                let slot = animated_batch_instances.len();
                animated_batch_instances.push((bi, ii));
                inst.anim_list_slot = Some(slot);
                batch_has_anim = true;
            } else {
                inst.anim_list_slot = None;
            }
        }
        if batch_has_anim {
            animated_batches.push(bi);
        }
    }
    let animated_lights: Vec<usize> = lights
        .iter()
        .enumerate()
        .filter_map(|(li, l)| (!l.anim_chain.is_empty()).then_some(li))
        .collect();
    (animated_batch_instances, animated_batches, animated_lights)
}

/// Fields of [`eval_anim_chain`]'s result that instance animation reads.
#[derive(Clone, Copy, Default)]
struct InstanceChainEval {
    world: Mat4,
    emissive: bool,
    color_override: Option<[f32; 4]>,
    visible: bool,
}

/// Evaluates `inst`'s animation chain. An empty chain (object-behavior-only instances) yields
/// exactly what [`eval_anim_chain`] returns for it, without the call.
fn eval_instance_chain(inst: &BatchInstance, time_sec: f32, eorzea_hour: f32) -> InstanceChainEval {
    if inst.anim_chain.is_empty() {
        return InstanceChainEval {
            world: inst.root_world,
            emissive: inst.base_emissive_enabled,
            color_override: None,
            visible: true,
        };
    }
    let ev = eval_anim_chain(
        inst.root_world,
        &inst.anim_chain,
        AnimEvalContext {
            time_sec,
            eorzea_hour,
            seed: inst.anim_seed,
        },
        inst.base_emissive_enabled,
        true,
        true,
    );
    InstanceChainEval {
        world: ev.world,
        emissive: ev.emissive,
        color_override: ev.color_override,
        visible: ev.visible,
    }
}

/// Time-dependent state of one animated instance, evaluated off the instance alone.
#[derive(Clone, Copy, Default)]
pub(crate) struct InstanceAnimEval {
    chain: InstanceChainEval,
    behavior_visible: bool,
    emissive_weight: f32,
}

fn eval_instance_anim(
    inst: &BatchInstance,
    time_sec: f32,
    eorzea_hour: f32,
    weather: u16,
) -> InstanceAnimEval {
    let (behavior_visible, emissive_weight) = inst
        .object_behavior
        .as_ref()
        .map_or((true, 1.0), |b| b.evaluate(weather, eorzea_hour));
    InstanceAnimEval {
        chain: eval_instance_chain(inst, time_sec, eorzea_hour),
        behavior_visible,
        emissive_weight,
    }
}

impl SceneGpuData {
    pub(crate) fn update_animated_instances(
        &mut self,
        anim_time_sec: f32,
        reset_vel: bool,
        options: RenderOptions,
        anim_evals: &mut Vec<InstanceAnimEval>,
    ) {
        if self.animated_batch_instances.is_empty() && self.animated_lights.is_empty() {
            return;
        }
        let t = if options.scene.enable_sgb_anim {
            anim_time_sec
        } else {
            0.0
        };
        let eorzea_hour = options.atmosphere.eorzea_hour;
        let weather = self.env.active.weather_id;
        if self
            .last_sgb_anim_eval
            .is_some_and(|(en, lt, lh, previous_weather)| {
                previous_weather == weather
                    && en == options.scene.enable_sgb_anim
                    && (lt - t).abs() < 1e-6
                    && (lh - eorzea_hour).abs() < 1e-5
            })
        {
            // Keep previous-frame transform synced when animation is paused or timestamp unchanged.
            for &(bi, ii) in &self.animated_batch_instances {
                let inst = &mut self.batches[bi].instances[ii];
                inst.prev_world = inst.world;
            }
            return;
        }
        let first_eval = self.last_sgb_anim_eval.is_none();
        self.last_sgb_anim_eval = Some((options.scene.enable_sgb_anim, t, eorzea_hour, weather));
        let mut any_motion = false;
        let mut any_dir_shadow_motion = false;

        let batches = &self.batches;
        par_map_into(
            &self.animated_batch_instances,
            anim_evals,
            frame_thread_count(),
            |&(bi, ii)| eval_instance_anim(&batches[bi].instances[ii], t, eorzea_hour, weather),
        );
        for (&(bi, ii), anim) in self.animated_batch_instances.iter().zip(anim_evals.iter()) {
            let is_lightshaft = self.batches[bi].is_lightshaft;
            let is_transparent = self.batches[bi].is_transparent;
            let inst = &mut self.batches[bi].instances[ii];
            let old_world = inst.world;
            let old_vis = inst.visible;
            let old_bounds = (inst.aabb_min, inst.aabb_max);
            let ev = anim.chain;
            inst.prev_world = if reset_vel || first_eval {
                ev.world
            } else {
                old_world
            };
            inst.world = ev.world;
            inst.emissive_enabled = ev.emissive;
            inst.emissive_override = ev.color_override.unwrap_or([0.0; 4]);
            inst.obset_emissive_weight = anim.emissive_weight;
            inst.visible = ev.visible && anim.behavior_visible && !inst.editor_hidden;
            let moved = old_vis != inst.visible || !old_world.abs_diff_eq(ev.world, 1e-4);
            if moved {
                any_motion = true;
                if !is_transparent && inst.cast_dir_shadow {
                    any_dir_shadow_motion = true;
                }
            }
            // Bounds are a function of `world` alone and every writer keeps them in sync, so an
            // unchanged matrix (behavior-only and paused parts: ~45% outdoors) keeps its bounds.
            if let Some((lmin, lmax)) = inst.local_bounds
                && old_world != ev.world
            {
                let (mut bmin, mut bmax) = transform_aabb(lmin, lmax, ev.world, 0.15);
                if is_lightshaft {
                    bmin -= Vec3::splat(4.5);
                    bmax += Vec3::splat(4.5);
                }
                if bmin.is_finite() && bmax.is_finite() {
                    inst.aabb_min = bmin;
                    inst.aabb_max = bmax;
                }
            }
            if moved
                && !is_transparent
                && inst.cast_omni_shadow
                && !inst.is_chandelier
                && (options.scene.show_furniture || !inst.is_furniture)
            {
                self.shadow_changes.caster(
                    inst.owner_furniture_id,
                    old_vis.then_some(old_bounds),
                    inst.visible.then_some((inst.aabb_min, inst.aabb_max)),
                );
            }
        }

        for &bi in &self.animated_batches {
            let batch = &mut self.batches[bi];
            let mut bmin = Vec3::splat(f32::INFINITY);
            let mut bmax = Vec3::splat(f32::NEG_INFINITY);
            for inst in &batch.instances {
                bmin = bmin.min(inst.aabb_min);
                bmax = bmax.max(inst.aabb_max);
            }
            if bmin.is_finite() && bmax.is_finite() {
                batch.batch_aabb_min = bmin;
                batch.batch_aabb_max = bmax;
            }
        }

        let lights_moved = self.update_animated_lights(t, eorzea_hour);
        if any_motion || lights_moved {
            self.bump_animation_epoch(any_dir_shadow_motion);
        }
    }

    fn update_animated_lights(&mut self, t: f32, eorzea_hour: f32) -> bool {
        let mut any_motion = false;
        for &li in &self.animated_lights {
            let light = &mut self.scene_lights[li];
            let old_world = light.world;
            let old_vis = light.visible;
            let ev = eval_anim_chain(
                light.root_world,
                &light.anim_chain,
                AnimEvalContext {
                    time_sec: t,
                    eorzea_hour,
                    seed: light.anim_seed,
                },
                true,
                light.base_light_active,
                true,
            );
            if !ev.world.is_finite() {
                light.visible = false;
                if old_vis {
                    self.shadow_changes.lights.push(li);
                    any_motion = true;
                }
                continue;
            }
            light.world = ev.world;
            light.position = (ev.world * glam::Vec4::W).truncate();
            light.direction = (ev.world * glam::Vec4::Z)
                .truncate()
                .normalize_or(Vec3::NEG_Y);
            let c0 = ev.world.x_axis.truncate();
            let c1 = ev.world.y_axis.truncate();
            let c2 = ev.world.z_axis.truncate();
            light.world_scale = ((c0.length() + c1.length() + c2.length()) / 3.0).max(0.1);
            light.plane_extents = [c0.length().max(0.01), c1.length().max(0.01)];
            light.visible = ev.light_active && ev.visible && !light.editor_hidden;
            if let Some(ov) = ev.light_color_override
                && ov[3] > 0.0
            {
                if ev.light_color_is_scalar {
                    light.color_linear = [
                        light.base_color_linear[0] * ev.light_color_scalar_mul,
                        light.base_color_linear[1] * ev.light_color_scalar_mul,
                        light.base_color_linear[2] * ev.light_color_scalar_mul,
                    ];
                } else {
                    light.color_linear = [ov[0], ov[1], ov[2]];
                }
            } else {
                light.color_linear = light.base_color_linear;
            }
            if old_vis != light.visible || !old_world.abs_diff_eq(ev.world, 1e-4) {
                self.shadow_changes.lights.push(li);
                any_motion = true;
            }
        }

        any_motion
    }
}
