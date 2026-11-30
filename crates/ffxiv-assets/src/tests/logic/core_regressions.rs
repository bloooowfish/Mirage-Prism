// Register pure core regressions in one libtest namespace. Each suite's implementation lives next
// to the private core state it exercises. Only test builds see these suite types.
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
