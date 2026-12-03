mod codec;
mod custom_design;
mod export;
mod furniture_import;
mod import;
mod input;
mod wire;

pub use codec::{decode_preset_json, encode_makeplace_json};
pub(crate) use codec::{makeplace_quat_to_yaw, yaw_to_makeplace_quat};
#[cfg(test)]
pub(crate) use codec::{mp_house_size_label, parse_mp_renovation_row};
pub use custom_design::{
    decode_rmp_custom_design_value, is_rmp_custom_design_root, peek_rmp_custom_design_name,
};
#[cfg(test)]
pub(crate) use export::export_interior_fixtures;
pub use input::PresetInput;
pub use wire::{MpBasicItem, MpFixture, MpFurniture, MpLayout, MpTransform};

// Re-exports required by `use super::*` in `input.rs` and `furniture_import.rs`.
pub(super) use crate::catalog::HousingCatalog;
pub(super) use crate::editor::document::{
    EstateShellConfig, ObjectGroup, PRESET_FORMAT_TAG, PlacedObject, PresetDocument,
    PresetMetadata, Transform3D,
};
pub(super) use crate::housing_scene::ids::{GroupId, ObjectId, ZoneScope};
pub(super) use anyhow::{Context, Result, bail};
pub(super) use codec::{clean_zero, stain_to_mp_hex};
pub(super) use import::{layout_ext, makeplace_to_document};
pub(super) use serde_json::Value;
pub(super) use wire::{MIRAGE_PRISM_PROP_KEY, MiragePrismFurnitureExt};
