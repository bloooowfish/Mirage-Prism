use super::apply_envb_for_weather;
use super::lighting_keys::patch_global_lighting_from_envb_bytes;
use super::weather::{extract_weather_preset_from_envb, pick_amb_slot};
use super::{
    AmbKeyframe, AmbSlotData, DAY_SECONDS, ZoneEnvLocation, ZoneEnvSpace, ZoneEnvironment,
    ZoneWeatherPreset,
};
use crate::assets::normalize_path;
use glam::Vec3;
use physis::amb::{Amb, AmbSubType, SecondOrderSphericalHarmonics};
use physis::envb::Envb;
use physis::layer::LayerEntryData;
use physis::lgb::Lgb;
use physis::{Platform, ReadableFile};
use std::collections::HashMap;

macro_rules! report_parse_failure {
    ($kind:literal) => {{
        static OCCURRENCES: std::sync::atomic::AtomicUsize =
            std::sync::atomic::AtomicUsize::new(0);
        let count = OCCURRENCES
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            .wrapping_add(1);
        if count.is_power_of_two() {
            tracing::warn!(target: "mirage_prism::assets::sqpack", error_kind = $kind, count,
                "Environment resource decode failed");
        }
    }};
}
pub(super) use report_parse_failure;

fn sh_to_dot_vec(sh: &SecondOrderSphericalHarmonics) -> Option<[f32; 4]> {
    // Retail FFXIV `SH_Project` (`0x1400862C0`) & `g_AmbientParamArray` (`0x14026ED9D`)
    // use positive (+1.0233279) L1 components without Condon-Shortley negation.
    let v = [sh.l1_x, sh.l1_y, sh.l1_z, sh.l0_constant];
    if v.iter().all(|f| f.is_finite()) {
        Some(v)
    } else {
        None
    }
}

#[derive(Clone)]
pub(super) struct ParsedAmbAll {
    pub(super) sky_vis_sh_l0: f32,
    pub(super) slots: Vec<AmbSlotData>,
}

impl ParsedAmbAll {
    pub(super) fn slot_or_fallback(&self, active_slot: usize) -> Option<&AmbSlotData> {
        pick_amb_slot(&self.slots, active_slot)
    }
}

pub(super) fn parse_amb_all_bytes(amb_bytes: &[u8]) -> Option<ParsedAmbAll> {
    let amb = match Amb::from_existing(Platform::Win32, amb_bytes) {
        Ok(a) => a,
        Err(_) => {
            report_parse_failure!("invalid_amb");
            return None;
        }
    };
    let mut out = ParsedAmbAll {
        sky_vis_sh_l0: 0.0,
        slots: Vec::new(),
    };
    match &amb.data {
        AmbSubType::AmbientWeather(aw) => {
            if aw
                .sky_visibility_spherical_harmonics
                .l0_constant
                .is_finite()
            {
                out.sky_vis_sh_l0 = aw.sky_visibility_spherical_harmonics.l0_constant;
            }
            out.slots.reserve(aw.entries.len());
            for list in &aw.entries {
                let mut slot = AmbSlotData::default();
                for kf in list {
                    if let (Some(r), Some(g), Some(b)) = (
                        sh_to_dot_vec(&kf.ambient_light.red),
                        sh_to_dot_vec(&kf.ambient_light.green),
                        sh_to_dot_vec(&kf.ambient_light.blue),
                    ) {
                        slot.amb_keyframes.push(AmbKeyframe {
                            time_sec: kf.time_of_day.rem_euclid(DAY_SECONDS),
                            rgb: [r, g, b],
                        });
                    }
                }
                slot.amb_keyframes
                    .sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
                if let Some(first) = slot.amb_keyframes.first() {
                    slot.ambient_sh_r = first.rgb[0];
                    slot.ambient_sh_g = first.rgb[1];
                    slot.ambient_sh_b = first.rgb[2];
                }
                out.slots.push(slot);
            }
        }
        AmbSubType::SkylightSkySetDatabase(db) => {
            let mut slot = AmbSlotData::default();
            if let Some(sample) = db.samples.first() {
                if let Some(r) = sh_to_dot_vec(&sample.ambient_light.red) {
                    slot.ambient_sh_r = r;
                }
                if let Some(g) = sh_to_dot_vec(&sample.ambient_light.green) {
                    slot.ambient_sh_g = g;
                }
                if let Some(b) = sh_to_dot_vec(&sample.ambient_light.blue) {
                    slot.ambient_sh_b = b;
                }
            }
            out.slots.push(slot);
        }
    }
    Some(out)
}

pub(super) fn parse_skylight_database_bytes(
    bytes: &[u8],
) -> Option<HashMap<u16, Vec<[[f32; 4]; 3]>>> {
    let parsed = match Amb::from_existing(Platform::Win32, bytes) {
        Ok(a) => a,
        Err(_) => {
            report_parse_failure!("invalid_skylight");
            return None;
        }
    };
    let AmbSubType::SkylightSkySetDatabase(db) = parsed.data else {
        return None;
    };
    let mut out = HashMap::with_capacity(db.sky_sets.len());
    for desc in &db.sky_sets {
        let first = desc.first_sample_index as usize;
        let count = desc.sample_count as usize;
        let Some(slice) = first
            .checked_add(count)
            .and_then(|end| db.samples.get(first..end))
        else {
            continue;
        };
        let mut samples = Vec::with_capacity(slice.len());
        for s in slice {
            if let (Some(r), Some(g), Some(b)) = (
                sh_to_dot_vec(&s.ambient_light.red),
                sh_to_dot_vec(&s.ambient_light.green),
                sh_to_dot_vec(&s.ambient_light.blue),
            ) {
                samples.push([r, g, b]);
            }
        }
        if !samples.is_empty() {
            out.insert(desc.sky_set_id, samples);
        }
    }
    Some(out)
}

pub(super) fn build_sub_envb_for_candidates(
    bytes: &[u8],
    envb: &Envb,
    candidates: &[(usize, u16)],
    active_weather_id: u16,
) -> ZoneEnvironment {
    let mut sub = ZoneEnvironment::default();
    if candidates.is_empty() {
        let target_w = (active_weather_id != 0).then_some(active_weather_id);
        apply_envb_for_weather(envb, target_w, &mut sub);
        patch_global_lighting_from_envb_bytes(bytes, target_w, &mut sub);
        return sub;
    }
    let presets: Vec<ZoneWeatherPreset> = candidates
        .iter()
        .map(|&(slot, wid)| extract_weather_preset_from_envb(envb, bytes, slot, wid))
        .collect();
    let initial_idx = presets
        .iter()
        .position(|p| p.weather_id == active_weather_id)
        .unwrap_or(0);
    let initial = presets[initial_idx].clone();
    sub.weather_presets = presets;
    sub.apply_weather_preset(&initial);
    sub
}

pub(super) fn collect_environment_locations(
    lgb: &Lgb,
    masks: &HashMap<(u32, u32), f32>,
    env: &mut ZoneEnvironment,
) {
    // 2. Scan ALL LGB layers (including BG_018!) for ALL EnvSpace & EnvLocation entries
    for chunk in &lgb.chunks {
        for layer in &chunk.layers {
            for obj in &layer.objects {
                match &obj.data {
                    LayerEntryData::EnvSpace(sp) => {
                        let p = normalize_path(&sp.asset_path.value);
                        if !p.is_empty() {
                            if env.envb_path.is_none() && p.ends_with(".envb") {
                                env.envb_path = Some(p.clone());
                            }
                            let center = Vec3::from(obj.transform.translation);
                            let half_extents = Vec3::new(
                                obj.transform.scale[0].abs() * 0.5,
                                obj.transform.scale[1].abs() * 0.5,
                                obj.transform.scale[2].abs() * 0.5,
                            );
                            env.env_spaces.push(ZoneEnvSpace {
                                envb_path: p,
                                index: -1,
                                env_location_instance_id: sp.bound_instance_id as i32,
                                priority: sp.priority,
                                effective_range: sp.effective_range,
                                ssao_mask: masks
                                    .get(&(layer.header.layer_id, obj.instance_id))
                                    .copied()
                                    .unwrap_or(1.0),
                                center,
                                rotation: obj.transform.rotation,
                                half_extents,
                                shape: sp.shape as i32,
                                ..ZoneEnvSpace::default()
                            });
                        }
                    }
                    LayerEntryData::EnvLocation(loc) => {
                        let amb_p = normalize_path(&loc.ambient_light_asset_path.value);
                        let map_p = normalize_path(&loc.env_map_asset_path.value);
                        env.env_locations.push(ZoneEnvLocation {
                            instance_id: obj.instance_id,
                            amb_path: amb_p.clone(),
                            env_map_path: map_p.clone(),
                        });
                        if !amb_p.is_empty() && env.amb_path.is_none() {
                            env.amb_path = Some(amb_p);
                        }
                        if !map_p.is_empty() && env.env_map_path.is_none() {
                            env.env_map_path = Some(map_p);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    if let Some(primary_loc_id) = env
        .env_spaces
        .first()
        .map(|s| s.env_location_instance_id)
        .filter(|&id| id > 0)
        && let Some(loc) = env
            .env_locations
            .iter()
            .find(|l| l.instance_id == primary_loc_id as u32)
    {
        if !loc.amb_path.is_empty() {
            env.amb_path = Some(loc.amb_path.clone());
        }
        if !loc.env_map_path.is_empty() {
            env.env_map_path = Some(loc.env_map_path.clone());
        }
    }
}
