use crate::renderer::lighting_passes::{CascadeUpdate, CasterLayer, plan_cascade_update};

#[test]
fn static_and_dynamic_layers_partition_every_caster() {
    for animated in [false, true] {
        assert!(CasterLayer::All.includes(animated));
        assert_ne!(
            CasterLayer::Static.includes(animated),
            CasterLayer::Dynamic.includes(animated)
        );
    }
    assert!(CasterLayer::Static.includes(false));
    assert!(CasterLayer::Dynamic.includes(true));
}

#[test]
fn unchanged_animation_epoch_reuses_the_cascade() {
    assert_eq!(
        plan_cascade_update(Some((7, None)), 7, 3, false),
        CascadeUpdate::Reuse
    );
    assert_eq!(
        plan_cascade_update(Some((7, Some(3))), 7, 3, true),
        CascadeUpdate::Reuse
    );
}

#[test]
fn animation_only_change_redraws_the_animated_layer() {
    assert_eq!(
        plan_cascade_update(Some((7, Some(3))), 8, 3, true),
        CascadeUpdate::AnimatedLayer
    );
}

#[test]
fn static_change_or_missing_static_layer_redraws_everything() {
    // Static epoch moved on (an edit), so the saved static layer is stale.
    assert_eq!(
        plan_cascade_update(Some((7, Some(3))), 9, 4, true),
        CascadeUpdate::Full
    );
    // Last drawn without a static layer.
    assert_eq!(
        plan_cascade_update(Some((7, None)), 8, 3, true),
        CascadeUpdate::Full
    );
    // Layering is off now: the saved layer is never used.
    assert_eq!(
        plan_cascade_update(Some((7, Some(3))), 8, 3, false),
        CascadeUpdate::Full
    );
    // View changed or nothing cached.
    assert_eq!(plan_cascade_update(None, 8, 3, true), CascadeUpdate::Full);
}
