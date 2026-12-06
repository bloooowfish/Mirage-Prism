use super::*;
use crate::renderer::frame_parallel::frame_thread_count;
use crate::renderer::types::BatchInstance;

mod apply;
pub(crate) use apply::plan_anim_runs;
use apply::{AnimFrameParams, AnimRunOut, anim_run_target, run_anim_frame};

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

/// Time-dependent state of one animated instance, evaluated off the instance alone, plus what
/// it changes against the instance's current state (final visibility, whether it moved, its
/// new world bounds).
struct InstanceAnimEval {
    chain: InstanceChainEval,
    emissive_weight: f32,
    /// Visibility after the chain, the object behavior and the editor hide flag.
    visible: bool,
    /// Visibility or world changed against the instance's current state.
    moved: bool,
    /// New world bounds when the world matrix changed and the transformed bounds are finite.
    bounds: Option<(Vec3, Vec3)>,
}

/// Per-frame buffers of [`SceneGpuData::update_animated_instances`], kept for their allocations.
#[derive(Default)]
pub(crate) struct AnimFrameScratch {
    runs: Vec<std::ops::Range<usize>>,
    run_outs: Vec<AnimRunOut>,
}

/// World bounds of `local` under `world`, padded like every other instance bounds writer.
fn animated_world_bounds(
    (lmin, lmax): (Vec3, Vec3),
    world: Mat4,
    is_lightshaft: bool,
) -> Option<(Vec3, Vec3)> {
    let (mut bmin, mut bmax) = transform_aabb(lmin, lmax, world, 0.15);
    if is_lightshaft {
        bmin -= Vec3::splat(4.5);
        bmax += Vec3::splat(4.5);
    }
    (bmin.is_finite() && bmax.is_finite()).then_some((bmin, bmax))
}

fn eval_instance_anim(
    inst: &BatchInstance,
    is_lightshaft: bool,
    time_sec: f32,
    eorzea_hour: f32,
    weather: u16,
) -> InstanceAnimEval {
    let (behavior_visible, emissive_weight) = inst
        .object_behavior
        .as_ref()
        .map_or((true, 1.0), |b| b.evaluate(weather, eorzea_hour));
    let chain = eval_instance_chain(inst, time_sec, eorzea_hour);
    let visible = chain.visible && behavior_visible && !inst.editor_hidden;
    let moved = inst.visible != visible || !inst.world.abs_diff_eq(chain.world, 1e-4);
    // Bounds are a function of `world` alone and every writer keeps them in sync, so an
    // unchanged matrix (behavior-only and paused parts: ~45% outdoors) keeps its bounds.
    let bounds = inst
        .local_bounds
        .filter(|_| inst.world != chain.world)
        .and_then(|local| animated_world_bounds(local, chain.world, is_lightshaft));
    InstanceAnimEval {
        chain,
        emissive_weight,
        visible,
        moved,
        bounds,
    }
}

impl SceneGpuData {
    pub(crate) fn update_animated_instances(
        &mut self,
        anim_time_sec: f32,
        reset_vel: bool,
        options: RenderOptions,
        anim: &mut AnimFrameScratch,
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
        let (any_motion, any_dir_shadow_motion) = self.run_instance_animation(
            anim,
            AnimFrameParams {
                time_sec: t,
                eorzea_hour,
                weather,
                snap_prev_world: reset_vel || first_eval,
                refresh_all_bounds: first_eval,
                show_furniture: options.scene.show_furniture,
            },
        );
        let lights_moved = self.update_animated_lights(t, eorzea_hour);
        if any_motion || lights_moved {
            self.bump_animation_epoch(any_dir_shadow_motion);
        }
    }

    /// Evaluates the animated instances and writes the results, refreshes the bounds union of
    /// their batches and records local-shadow caster changes. Returns whether anything moved
    /// and whether a directional-shadow caster moved.
    fn run_instance_animation(
        &mut self,
        anim: &mut AnimFrameScratch,
        params: AnimFrameParams,
    ) -> (bool, bool) {
        let threads = frame_thread_count();
        let insts = &self.animated_batch_instances;
        plan_anim_runs(insts, anim_run_target(insts, threads), &mut anim.runs);
        if anim.run_outs.len() < anim.runs.len() {
            anim.run_outs
                .resize_with(anim.runs.len(), AnimRunOut::default);
        }
        run_anim_frame(
            &mut self.batches,
            insts,
            &anim.runs,
            &mut anim.run_outs,
            threads,
            params,
        );
        let mut any_motion = false;
        let mut any_dir_shadow_motion = false;
        for out in &mut anim.run_outs[..anim.runs.len()] {
            any_motion |= out.any_motion;
            any_dir_shadow_motion |= out.any_dir_shadow_motion;
            self.shadow_changes.append_casters(&mut out.shadow_changes);
        }
        (any_motion, any_dir_shadow_motion)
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
