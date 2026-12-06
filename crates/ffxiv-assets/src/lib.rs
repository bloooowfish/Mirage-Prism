//! FFXIV 7.58 SqPack, Excel and asset format parsers plus core diagnostics (CPU only).
//!
//! Lowest layer of the rendering core: no Direct3D, Win32, scene or renderer dependencies.

// Keep the historical `crate::assets::...` paths of the former single crate resolvable.
use crate as assets;

mod bytes;
pub mod diag;
mod game_assets;
mod sqpack;
/// Installed-game fixture locations shared by core and downstream test suites.
#[cfg(any(test, feature = "test-hooks"))]
pub mod test_fixtures;

#[cfg(test)]
mod tests;

pub mod anim;
pub mod avfx;
pub mod chara;
pub mod env;
pub mod exd_fast;
pub mod light_clip;
pub mod mdl;
pub mod mtrl;
pub mod pcb;
pub mod sgb_directory;
pub mod sgb_raw;
pub mod shcd;
pub mod shpk;
pub mod skeleton;
pub mod spm;
pub mod tera;
pub mod tex;
pub mod worker_pool;

pub use bytes::{
    normalize_path, read_cstr, read_f32, read_i32, read_u8, read_u16, read_u32, xiv_crc,
};
pub use game_assets::GameAssets;
pub use sqpack::{FastSqPack, SqPackLocation, SqPackReaderPool};
pub use worker_pool::{Lane, WorkerPool, global_worker_pool};
