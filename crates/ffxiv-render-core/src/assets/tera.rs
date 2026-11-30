//! FFXIV `terrain.tera` (`bgplate/`) header and plate coordinate parser.

use anyhow::{Context, Result, bail};
use glam::Vec3;

use super::{normalize_path, read_f32, read_u32};

/// Header size in bytes before the `(i16, i16)` plate coordinate table.
pub const TERA_HEADER_SIZE: usize = 52;

/// Single terrain plate entry from `terrain.tera`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TeraPlate {
    /// Zero-based plate index matching `{index:04}.mdl` inside `bgplate/`.
    pub index: usize,
    /// Grid X coordinate in plate units.
    pub x: i16,
    /// Grid Z coordinate in plate units.
    pub z: i16,
}

/// Parsed FFXIV `terrain.tera` layout descriptor.
#[derive(Clone, Debug, PartialEq)]
pub struct TerrainTera {
    pub version: u32,
    pub plate_size: u32,
    pub clip_distance: f32,
    pub plates: Vec<TeraPlate>,
}

impl TerrainTera {
    /// Parses a raw `terrain.tera` binary buffer.
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < TERA_HEADER_SIZE {
            bail!(
                "terrain.tera too small: {} bytes (expected at least {TERA_HEADER_SIZE})",
                bytes.len()
            );
        }
        let version = read_u32(bytes, 0)?;
        let plate_count = usize::try_from(read_u32(bytes, 4)?)
            .context("terrain.tera plate_count overflows usize")?;
        let plate_size = read_u32(bytes, 8)?;
        let clip_distance = read_f32(bytes, 16)?;

        let required = TERA_HEADER_SIZE
            .checked_add(plate_count.checked_mul(4).context("plate_count overflow")?)
            .context("terrain.tera size overflow")?;
        if bytes.len() < required {
            bail!(
                "terrain.tera truncated: {} bytes for {plate_count} plates (need {required})",
                bytes.len()
            );
        }

        let mut plates = Vec::with_capacity(plate_count);
        for index in 0..plate_count {
            let off = TERA_HEADER_SIZE + index * 4;
            let x = i16::from_le_bytes([bytes[off], bytes[off + 1]]);
            let z = i16::from_le_bytes([bytes[off + 2], bytes[off + 3]]);
            plates.push(TeraPlate { index, x, z });
        }

        Ok(Self {
            version,
            plate_size,
            clip_distance,
            plates,
        })
    }

    /// World-space center translation of a terrain plate in zone coordinates.
    ///
    /// Retail `bgplate/{i:04}.mdl` meshes are authored centered in `[-plate_size/2, +plate_size/2]`,
    /// so grid cell `(x, z)` spans `[x * size, (x + 1) * size]` and sits at
    /// `((x + 0.5) * size, 0, (z + 0.5) * size)`.
    pub fn plate_translation(&self, plate: TeraPlate) -> Vec3 {
        let size = self.plate_size as f32;
        Vec3::new(
            (f32::from(plate.x) + 0.5) * size,
            0.0,
            (f32::from(plate.z) + 0.5) * size,
        )
    }

    /// Resolves the SqPack `.mdl` path for a terrain plate given the `bgplate` directory
    /// (e.g. `bg/ffxiv/sea_s1/hou/s1h1/bgplate`).
    pub fn plate_mdl_path(bgplate_dir: &str, plate: TeraPlate) -> String {
        let dir = bgplate_dir.trim_end_matches('/');
        format!("{dir}/{:04}.mdl", plate.index)
    }
}

/// Derives the `bgplate` directory from a `TerritoryType.Bg` value
/// (e.g. `"ffxiv/sea_s1/hou/s1h1/level/s1h1"` -> `"bg/ffxiv/sea_s1/hou/s1h1/bgplate"`).
pub fn bgplate_dir_from_territory_bg(bg_name: &str) -> String {
    let trimmed = normalize_path(bg_name);
    let trimmed = trimmed.strip_suffix(".lvb").unwrap_or(&trimmed);
    let level_dir = trimmed
        .rsplit_once('/')
        .map(|(dir, _)| dir)
        .unwrap_or(trimmed);
    let zone_dir = level_dir.strip_suffix("/level").unwrap_or(level_dir);
    format!("bg/{zone_dir}/bgplate")
}

/// Derives the `terrain.tera` SqPack path from a `TerritoryType.Bg` value.
pub fn terrain_tera_path_from_territory_bg(bg_name: &str) -> String {
    format!("{}/terrain.tera", bgplate_dir_from_territory_bg(bg_name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_header_and_half_offset_plate_translations() {
        let mut buf = vec![0u8; TERA_HEADER_SIZE + 8];
        buf[0..4].copy_from_slice(&0x0100_0003u32.to_le_bytes());
        buf[4..8].copy_from_slice(&2u32.to_le_bytes());
        buf[8..12].copy_from_slice(&128u32.to_le_bytes());
        buf[16..20].copy_from_slice(&1.0f32.to_le_bytes());
        buf[52..54].copy_from_slice(&(-1i16).to_le_bytes());
        buf[54..56].copy_from_slice(&(-1i16).to_le_bytes());
        buf[56..58].copy_from_slice(&0i16.to_le_bytes());
        buf[58..60].copy_from_slice(&1i16.to_le_bytes());

        let tera = TerrainTera::parse(&buf).expect("parse synthetic tera");
        assert_eq!(tera.version, 0x0100_0003);
        assert_eq!(tera.plate_size, 128);
        assert!((tera.clip_distance - 1.0).abs() < 1e-6);
        assert_eq!(tera.plates.len(), 2);
        assert_eq!(
            tera.plate_translation(tera.plates[0]),
            Vec3::new(-64.0, 0.0, -64.0)
        );
        assert_eq!(
            tera.plate_translation(tera.plates[1]),
            Vec3::new(64.0, 0.0, 192.0)
        );
        assert_eq!(
            TerrainTera::plate_mdl_path("bg/ffxiv/sea_s1/hou/s1h1/bgplate", tera.plates[1]),
            "bg/ffxiv/sea_s1/hou/s1h1/bgplate/0001.mdl"
        );
    }

    #[test]
    fn rejects_short_or_truncated_buffers() {
        assert!(TerrainTera::parse(&[0u8; 16]).is_err());

        let mut truncated = vec![0u8; TERA_HEADER_SIZE + 4];
        truncated[4..8].copy_from_slice(&3u32.to_le_bytes());
        assert!(TerrainTera::parse(&truncated).is_err());
    }

    #[test]
    fn derives_bgplate_and_tera_paths_from_territory_bg() {
        let bg = "ffxiv/sea_s1/hou/s1h1/level/s1h1";
        assert_eq!(
            bgplate_dir_from_territory_bg(bg),
            "bg/ffxiv/sea_s1/hou/s1h1/bgplate"
        );
        assert_eq!(
            terrain_tera_path_from_territory_bg(bg),
            "bg/ffxiv/sea_s1/hou/s1h1/bgplate/terrain.tera"
        );
    }
}
