mod camera;
#[cfg(any(debug_assertions, feature = "debug-compare"))]
mod capture;
mod environment;
mod fixtures;
mod lighting;
mod object_behavior;
pub(crate) mod regressions;
mod sgb;
mod sgb_events;
mod vfx;
mod window;
