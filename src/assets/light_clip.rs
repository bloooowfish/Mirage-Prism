use crate::assets::GameAssets;
use glam::Vec3;
use physis::lcb::Lcb;
use physis::{Platform, ReadableFile};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightClipBounds {
    pub min: Vec3,
    pub max: Vec3,
}

impl Default for LightClipBounds {
    fn default() -> Self {
        // Render::Light constructor (7.58, 0x14026acf1..0x14026ad14).
        Self {
            min: Vec3::splat(-10_000.0),
            max: Vec3::splat(10_000.0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LayoutLightKey {
    pub root: u32,
    pub members: [u8; 4],
}

impl LayoutLightKey {
    pub fn root(id: u32) -> Self {
        Self {
            root: id,
            members: [0; 4],
        }
    }

    pub fn child(mut self, id: u32, depth: usize) -> Option<Self> {
        *self.members.get_mut(depth.checked_sub(1)?)? = id.try_into().ok()?;
        Some(self)
    }
}

#[derive(Clone, Default)]
pub(crate) struct LightClipTable {
    entries: Vec<(LayoutLightKey, LightClipBounds)>,
    housing: bool,
}

impl LightClipTable {
    pub(crate) fn resolve_rows(
        entries: Vec<(LayoutLightKey, LightClipBounds)>,
        housing: bool,
    ) -> Self {
        Self { entries, housing }
    }

    pub fn load(assets: &mut GameAssets, path: Option<&str>, housing: bool) -> Self {
        let Some(bytes) = path.and_then(|path| assets.try_read_bytes(path)) else {
            return Self::default();
        };
        let Ok(file) = Lcb::from_existing(Platform::Win32, &bytes) else {
            return Self::default();
        };
        let entries = file
            .lccs
            .into_iter()
            .flat_map(|chunk| chunk.entries)
            .filter_map(|row| {
                let min = Vec3::from(row.min);
                let max = Vec3::from(row.max);
                if !(min.is_finite() && max.is_finite() && min.cmple(max).all()) {
                    return None;
                }
                Some((
                    LayoutLightKey {
                        root: row.instance_id,
                        members: row.members,
                    },
                    LightClipBounds { min, max },
                ))
            })
            .collect();
        Self::resolve_rows(entries, housing)
    }

    pub fn bounds(&self, key: Option<LayoutLightKey>) -> LightClipBounds {
        let Some(key) = key else {
            return LightClipBounds::default();
        };
        // 0x140740de0..0x140740e46: exact owner/member first; housing can fall
        // back to the first entry for that owner when a fixture has been swapped.
        self.entries
            .iter()
            .find(|(candidate, _)| *candidate == key)
            .or_else(|| {
                self.housing
                    .then(|| {
                        self.entries
                            .iter()
                            .find(|(candidate, _)| candidate.root == key.root)
                    })
                    .flatten()
            })
            .map_or_else(LightClipBounds::default, |(_, bounds)| *bounds)
    }
}
