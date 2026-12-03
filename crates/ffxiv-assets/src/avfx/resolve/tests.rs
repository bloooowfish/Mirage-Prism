use super::*;
use crate::assets::avfx::{AvfxParticleCurves, AvfxResolvedInstance, ParsedAvfx};

fn tl_root(emit_idx: usize, binder: Option<usize>, timeline_mask: u32) -> TimelineRoot {
    TimelineRoot {
        emit_idx,
        binder,
        timeline_mask,
        start_frame: 0,
        end_frame: None,
    }
}

fn link(target: usize) -> EmitItemLink {
    EmitItemLink {
        target_idx: target,
        enabled: true,
        count: 1,
        color_inheritance: super::ColorInheritance::None,
        spawn_on_start: false,
        override_life: None,
        override_variation: 0,
        start_frame: 0.0,
        create_prob: 100.0,
    }
}
fn emit(pos: f32, children: &[usize], particles: &[usize]) -> ParsedEmit {
    ParsedEmit {
        static_tf: EmitTransform {
            pos: [pos, 0., 0.],
            rot: [0.; 3],
            scale: [1.; 3],
        },
        params: Default::default(),
        ptcl_links: particles.iter().copied().map(link).collect(),
        emit_links: children.iter().copied().map(link).collect(),
    }
}
impl crate::tests::logic::core_regressions::AvfxInstances {
    pub(crate) fn shared_child_keeps_two_parent_paths_and_a_cycle_does_not_hide_its_sibling() {
        let mut left = emit(1., &[2], &[]);
        left.emit_links[0].start_frame = 5.0;
        left.emit_links[0].override_life = Some(10.);
        let mut right = emit(3., &[2], &[]);
        right.emit_links[0].start_frame = 9.;
        let mut child = emit(2., &[2, 3], &[0]);
        child.ptcl_links[0].start_frame = 1.;
        let emitters = [left, right, child, emit(4., &[], &[1])];
        let defs = vec![Some(Default::default()); 2];
        let mut a = AvfxBinder::default();
        a.position[0] = 11.;
        let mut b = AvfxBinder::default();
        b.position[0] = 22.;
        let roots = [tl_root(0, Some(0), 1), tl_root(1, Some(1), 1)];
        let instances = resolve_particle_instances(&defs, &emitters, &roots, &[a, b]);
        assert_eq!(instances.len(), 4);
        let results: Vec<_> = instances
            .iter()
            .map(|d| {
                (
                    d.resolved
                        .emit_parent
                        .transform_point3(Vec3::from(d.resolved.emit_offset))
                        .x,
                    d.resolved.emit.start_frame,
                    d.resolved.binder_offset[0],
                    d.resolved.emit_override_life,
                )
            })
            .collect();
        assert_eq!(
            results,
            [
                (3., 6., 11., Some(10.)),
                (7., 5., 11., Some(10.)),
                (5., 10., 22., None),
                (9., 9., 22., None)
            ]
        );
    }
    pub(crate) fn disabled_or_missing_definitions_do_not_displace_the_next_live_instance() {
        let mut root = emit(0., &[], &[0, 1, 2, 94]);
        root.ptcl_links[0].enabled = false;
        let defs = [
            Some(Default::default()),
            None,
            Some(Default::default()),
            Some(Default::default()),
        ];
        let all = resolve_particle_instances(&defs, &[root], &[], &[]);
        assert_eq!(all.len(), 2);
    }
    pub(crate) fn preparation_cap_preserves_definition_order() {
        for count in [63, 64, 65] {
            let particles = (0..count)
                .map(|i| AvfxParticleDesc {
                    resolved: AvfxResolvedInstance {
                        emit_offset: [i as f32, 0., 0.],
                        ..Default::default()
                    },
                    ..Default::default()
                })
                .collect();
            let effect = ParsedAvfx {
                particles,
                ..Default::default()
            };
            let selected: Vec<_> = effect
                .prepared_particles()
                .map(|p| p.resolved.emit_offset[0] as usize)
                .collect();
            assert_eq!(selected, (0..count.min(64)).collect::<Vec<_>>());
        }
    }
    pub(crate) fn child_with_a_timeline_entry_keeps_each_callers_binder() {
        let emits = [emit(0.0, &[1], &[]), emit(0.0, &[], &[0])];
        let roots = [
            tl_root(0, Some(0), 1),
            tl_root(1, Some(1), 1),
            tl_root(1, Some(2), 1),
        ];
        let binders: Vec<_> = (0..3)
            .map(|i| AvfxBinder {
                position: [i as f32, 0., 0.],
                ..Default::default()
            })
            .collect();
        let instances =
            resolve_particle_instances(&[Some(Default::default())], &emits, &roots, &binders);
        assert_eq!(
            instances
                .iter()
                .map(|d| d.resolved.binder_index)
                .collect::<Vec<_>>(),
            [Some(0), Some(1), Some(2)]
        );
    }
}

#[test]
fn nested_particle_color_follows_its_actual_link_path() {
    let mut root = emit(0., &[1], &[]);
    let mut inner = emit(0., &[], &[0]);
    inner.ptcl_links[0].color_inheritance = ColorInheritance::Live;
    root.emit_links[0].color_inheritance = ColorInheritance::AtBirth;
    let defs = vec![Some(AvfxParticleDesc::default())];
    let mut emits = vec![root, inner];
    let resolved = resolve_particle_instances(&defs, &emits, &[], &[]);
    assert_eq!(
        resolved[0]
            .resolved
            .parent_colors
            .iter()
            .map(|p| p.mode)
            .collect::<Vec<_>>(),
        vec![ColorInheritance::Live, ColorInheritance::AtBirth]
    );
    emits[0].emit_links[0].color_inheritance = ColorInheritance::None;
    let resolved = resolve_particle_instances(&defs, &emits, &[], &[]);
    assert_eq!(resolved[0].resolved.parent_colors.len(), 1);
}

#[test]
fn continuous_parent_flattens_finite_child_burst_and_preserves_looping_child() {
    use crate::assets::avfx::AvfxCurve1;

    let mut parent = emit(0., &[1], &[]);
    parent.params.emitter_variety = 3;
    parent.params.create_interval = AvfxCurve1 {
        keys: vec![(0., 3.)],
        ..Default::default()
    };
    parent.emit_links[0].spawn_on_start = false;

    let mut child = emit(0., &[], &[0, 1]);
    child.ptcl_links[0].spawn_on_start = true;
    child.ptcl_links[1].spawn_on_start = true;

    let finite_def = AvfxParticleDesc {
        curves: AvfxParticleCurves {
            life_frames: 24.,
            ..Default::default()
        },
        ..Default::default()
    };
    let looping_def = AvfxParticleDesc {
        curves: AvfxParticleCurves {
            life_frames: 200.,
            loop_start_frames: 0.,
            loop_end_frames: 200.,
            ..Default::default()
        },
        ..Default::default()
    };
    let defs = vec![Some(finite_def), Some(looping_def)];
    let resolved =
        resolve_particle_instances(&defs, &[parent, child], &[tl_root(0, None, 1 << 2)], &[]);
    assert_eq!(resolved.len(), 2);
    assert!(!resolved[0].resolved.spawn_on_start);
    assert_eq!(resolved[0].resolved.emit.emitter_variety, 3);
    assert_eq!(resolved[0].resolved.timeline_mask, 1 << 2);
    assert!(resolved[1].resolved.spawn_on_start);
    assert_eq!(resolved[1].resolved.timeline_mask, 1 << 2);
}
