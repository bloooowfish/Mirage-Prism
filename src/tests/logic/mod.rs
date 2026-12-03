mod camera;
#[cfg(any(debug_assertions, feature = "debug-compare"))]
mod capture;
mod catalog;
mod editor_commands;
mod fixture_inputs;
mod launch_preferences;
mod live_edit;
pub(crate) mod regressions;
mod runtime_diagnostics;
mod window;

mod stage2_pointer;
