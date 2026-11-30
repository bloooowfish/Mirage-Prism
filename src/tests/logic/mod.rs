mod camera;
#[cfg(any(debug_assertions, feature = "debug-compare"))]
mod capture;
mod catalog;
mod editor_kernel;
mod editor_ui_vm;
mod employment_npc;
mod fixture_inputs;
mod fixtures;
mod gizmo;
mod i18n_locales;
mod icon_atlas;
mod input_arbitration;
mod launch_preferences;
mod live_edit;
mod m4_integration;
mod picking;
mod preset_repo;
mod preset_schema;
pub(crate) mod regressions;
mod runtime_diagnostics;
mod sgb_directory;
mod shell_collision;
mod validation;
mod window;

mod stage2_pointer;
