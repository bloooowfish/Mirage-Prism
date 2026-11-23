use std::collections::HashMap;
use std::sync::Arc;

use physis::envs::EnvTimelineElement;
use physis::layer::{Layer, LayerEntryType};
use physis::obsb::Obsb;
use physis::{Platform, ReadableFile};

use crate::assets::{GameAssets, normalize_path, read_i32};

#[derive(Clone, Debug)]
pub(crate) struct ObjectBehavior {
    curves: Arc<VisibilityCurves>,
    drive_visibility: bool,
    drive_emissive: bool,
}

impl ObjectBehavior {
    pub(crate) fn evaluate(&self, weather: u16, hour: f32) -> (bool, f32) {
        let weight = self.curves.weight(weather, hour);
        (
            !self.drive_visibility || weight > 0.0,
            if self.drive_emissive { weight } else { 1.0 },
        )
    }
}

#[derive(Clone, Debug)]
pub(crate) struct VisibilityKey {
    pub(crate) time: f32,
    pub(crate) duration: u16,
    pub(crate) visible: bool,
}

#[derive(Debug)]
struct VisibilityCurves(HashMap<u32, Vec<VisibilityKey>>);

impl VisibilityCurves {
    fn read(bytes: &[u8]) -> Option<Self> {
        let parsed = Obsb::from_existing(Platform::Win32, bytes).ok()?;
        let mut owners = HashMap::new();
        for env in &parsed.envs {
            for section in &env.sections {
                for timeline in &section.timelines {
                    if let EnvTimelineElement::ObjectVisibility(keys) = &timeline.data {
                        let mut keys: Vec<_> = keys
                            .iter()
                            .filter(|k| (0.0..86_400.0).contains(&k.time))
                            .map(|k| VisibilityKey {
                                time: k.time,
                                duration: k.transition_duration,
                                visible: k.visible,
                            })
                            .collect();
                        keys.sort_by(|a, b| a.time.total_cmp(&b.time));
                        if !keys.is_empty() {
                            owners.insert(section.owner_id, keys);
                        }
                    }
                }
            }
        }
        (!owners.is_empty()).then_some(Self(owners))
    }

    fn weight(&self, owner: u16, hour: f32) -> f32 {
        let Some(keys) = self.0.get(&u32::from(owner)) else {
            return 1.0;
        };
        visibility_weight(keys, hour)
    }
}

pub(crate) fn visibility_weight(keys: &[VisibilityKey], hour: f32) -> f32 {
    if keys.is_empty() || !hour.is_finite() {
        return 1.0;
    }
    let seconds = (hour * 3600.0).rem_euclid(86_400.0);
    let next = keys.partition_point(|k| k.time <= seconds) % keys.len();
    let index = (next + keys.len() - 1) % keys.len();
    let key = &keys[index];
    let before = &keys[(index + keys.len() - 1) % keys.len()];
    // The authored hold state uses ET; convert the centisecond fade at a natural ET clock rate.
    let duration_et = f32::from(key.duration) * (86_400.0 / 4_200.0 / 100.0);
    let delta = (seconds - key.time).rem_euclid(86_400.0);
    if duration_et <= 0.0 || delta >= duration_et || before.visible == key.visible {
        return f32::from(key.visible);
    }
    let t = delta / duration_et;
    if key.visible { t } else { 1.0 - t }
}

#[derive(Default)]
pub(super) struct BehaviorCache(HashMap<String, Option<Arc<VisibilityCurves>>>);

impl BehaviorCache {
    pub(super) fn background_parts(
        &mut self,
        assets: &mut GameAssets,
        layer: &Layer,
        common_path: Option<&str>,
    ) -> HashMap<u32, ObjectBehavior> {
        let mut out = HashMap::new();
        for enabled in &layer.header.object_set_enable_referenced {
            if enabled.asset_type != LayerEntryType::BgPart
                || !(enabled.ob_set_enable || enabled.ob_set_emissive_enable)
            {
                continue;
            }
            let explicit = layer
                .header
                .object_set_referenced
                .iter()
                .find(|r| {
                    r.asset_type == enabled.asset_type && r.instance_id == enabled.instance_id
                })
                .map(|r| r.obsb_path.value.as_str())
                .filter(|s| !s.is_empty());
            let Some(path) = explicit.or(common_path) else {
                continue;
            };
            let path = normalize_path(path);
            let curves = self.0.entry(path.clone()).or_insert_with(|| {
                let bytes = assets.try_read_bytes(&path)?;
                VisibilityCurves::read(&bytes).map(Arc::new)
            });
            if let Some(curves) = curves {
                out.insert(
                    enabled.instance_id,
                    ObjectBehavior {
                        curves: Arc::clone(curves),
                        drive_emissive: enabled.ob_set_emissive_enable,
                        drive_visibility: enabled.ob_set_enable,
                    },
                );
            }
        }
        out
    }
}

pub(crate) fn common_path(bytes: &[u8]) -> Option<&str> {
    let scn = super::sgb::find_scn1_chunk(bytes)?;
    let payload = scn.checked_add(8)?;
    let relative = |base: usize, field: usize| {
        let delta = read_i32(bytes, base.checked_add(field)?).ok()?;
        (delta > 0)
            .then(|| base.checked_add(delta as usize))
            .flatten()
    };
    let settings = relative(payload, 0x2c)?;
    let path = relative(settings, 0x28)?;
    let suffix = bytes.get(path..)?;
    let end = suffix.iter().position(|&b| b == 0)?;
    let path = std::str::from_utf8(&suffix[..end]).ok()?;
    path.ends_with(".obsb").then_some(path)
}
