mod camera;
#[cfg(any(debug_assertions, feature = "debug-compare"))]
mod capture;
mod catalog;
mod editor_kernel;
mod editor_ui_vm;
mod environment;
mod fixtures;
mod gizmo;
mod icon_atlas;
mod input_arbitration;
mod launch_preferences;
mod lighting;
mod live_edit;
mod m4_integration;
mod object_behavior;
mod picking;
mod preset_repo;
mod preset_schema;
pub(crate) mod regressions;
mod sgb;
mod sgb_events;
mod shell_collision;
mod validation;
mod vfx;
mod window;

mod stage2_pointer;
