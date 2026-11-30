// Register app-layer regressions in one libtest namespace. Each suite's implementation lives next
// to the private window state it exercises. Only test builds see these suite types.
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
WindowDrag:
button_up_then_capture_callback_restores_once,
focus_and_external_capture_loss_are_idempotent_in_either_order,
);

suite!(
FrameTiming:
five_fps_keeps_real_time_and_caps_camera_steps,
a_long_frame_counts_fully_towards_the_mean,
);
