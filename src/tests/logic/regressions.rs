// Register pure regressions in one libtest namespace. Each suite's implementation lives next
// to the private state it exercises. Only test builds see these suite types.
macro_rules! suite {
    ($suite:ident: $($case:ident),+ $(,)?) => {
        pub(crate) struct $suite;
        $(
            #[test]
            fn $case() { $suite::$case(); }
        )+
    };
}

suite!(
AvfxLinks:
normalize_independent_and_cumulative_link_tables,
);

suite!(
AvfxInstances:
shared_child_keeps_two_parent_paths_and_a_cycle_does_not_hide_its_sibling,
disabled_or_missing_definitions_do_not_displace_the_next_live_instance,
preparation_cap_preserves_definition_order,
child_with_a_timeline_entry_keeps_each_callers_binder,
);

suite!(
FrameHistory:
camera_jump_and_resize_invalidate_view_history,
);

suite!(
GpuWait:
waits_for_completion_and_stops_on_error,
);

suite!(
TransparentOrder:
transparent_runs_follow_view_depth_and_ties,
);

suite!(
ProbeSlices:
env_slices_resolve_empty_missing_and_dense_paths,
env_slices_reach_single_volume_and_global_shader_rows,
);

suite!(
ShadowQueue:
paused_shadow_work_completes_and_stays_idle,
newest_pose_keeps_its_place_and_failed_work_can_retry,
urgent_bakes_preempt_and_promote_deferred_caster_refreshes,
);

suite!(
ShadowSelection:
cold_ranking_matches_zero_hysteresis_and_boundaries_resist_chatter,
fading_slot_locks_defer_newcomers_and_dormant_windows_skip_ranking,
);

suite!(
ModelParticles:
particle_model_draw_counts_order_life_and_budget,
);

suite!(
WindowDrag:
button_up_then_capture_callback_restores_once,
focus_and_external_capture_loss_are_idempotent_in_either_order,
);

suite!(
FrameTiming:
five_fps_keeps_real_time_and_caps_camera_steps,
a_long_frame_counts_fully_towards_the_mean,
);

suite!(
ApricotBlend:
retail_target_states,
);
