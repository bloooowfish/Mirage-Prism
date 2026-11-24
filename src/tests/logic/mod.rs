mod camera;
#[cfg(any(debug_assertions, feature = "debug-compare"))]
mod capture;
mod catalog;
mod editor_kernel;
mod environment;
mod fixtures;
mod icon_atlas;
mod input_arbitration;
mod lighting;
mod object_behavior;
mod preset_repo;
mod preset_schema;
pub(crate) mod regressions;
mod sgb;
mod sgb_events;
mod vfx;
mod window;
