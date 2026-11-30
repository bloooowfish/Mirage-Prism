mod camera;
#[cfg(any(debug_assertions, feature = "debug-compare"))]
mod capture;
mod catalog;
mod fixture_inputs;
mod input_arbitration;
mod launch_preferences;
mod live_edit;
mod picking;
pub(crate) mod regressions;
mod runtime_diagnostics;
mod window;

mod stage2_pointer;
