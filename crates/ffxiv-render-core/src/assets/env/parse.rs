use super::apply_envb_for_weather;
use super::lighting_keys::patch_global_lighting_from_envb_bytes;
use super::sample::sample_sky_sh_from_slice;
use super::weather::{
    collect_envb_weather_owners, collect_zone_weather_candidates, extract_weather_preset_from_envb,
    pick_amb_slot,
};
use super::{
    AmbKeyframe, AmbSlotData, DAY_SECONDS, ZoneEnvLocation, ZoneEnvSpace, ZoneEnvironment,
    ZoneWeatherPreset,
};
use crate::assets::{GameAssets, normalize_path};
use glam::Vec3;
use physis::amb::{Amb, AmbSubType, SecondOrderSphericalHarmonics};
use physis::envb::Envb;
use physis::layer::LayerEntryData;
use physis::lgb::Lgb;
use physis::lvb::Lvb;
use physis::{Platform, ReadableFile};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};

macro_rules! report_parse_failure {
    ($kind:literal) => {{
        static OCCURRENCES: AtomicUsize = AtomicUsize::new(0);
        let count = OCCURRENCES.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        if count.is_power_of_two() {
            tracing::warn!(target: "mirage_prism::assets::sqpack", error_kind = $kind, count,
                "Environment resource decode failed");
        }
    }};
}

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
struct ParsedAmbAll {
    sky_vis_sh_l0: f32,
    slots: Vec<AmbSlotData>,
}

impl ParsedAmbAll {
    fn slot_or_fallback(&self, active_slot: usize) -> Option<&AmbSlotData> {
        pick_amb_slot(&self.slots, active_slot)
    }
}

fn parse_amb_all_bytes(amb_bytes: &[u8]) -> Option<ParsedAmbAll> {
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

fn load_amb_cached(
    assets: &mut GameAssets,
    amb_cache: &mut HashMap<String, Option<ParsedAmbAll>>,
    path: &str,
) -> Option<ParsedAmbAll> {
    if let Some(cached) = amb_cache.get(path) {
        return cached.clone();
    }
    let parsed = assets
        .try_read_bytes(path)
        .and_then(|bytes| parse_amb_all_bytes(&bytes));
    amb_cache.insert(path.to_string(), parsed.clone());
    parsed
}

/// Loads territory `.lvb` -> `.envb` and `.lgb` `EnvLocation` (`.amb` + cubemap `.tex`).
pub fn load_zone_environment(
    assets: &mut GameAssets,
    bg_name: &str,
    lgb: &Lgb,
    lgb_bytes: &[u8],
) -> ZoneEnvironment {
    let mut env = ZoneEnvironment::default();

    read_territory_lvb(assets, bg_name, &mut env);
    collect_environment_locations(lgb, &super::layout::finite_ssao_masks(lgb_bytes), &mut env);

    let mut amb_cache: HashMap<String, Option<ParsedAmbAll>> = HashMap::new();
    let candidates = populate_global_weather_presets(assets, &mut amb_cache, &mut env);
    populate_env_spaces(assets, &mut amb_cache, &candidates, &mut env);

    env
}

fn load_skylight_database(assets: &mut GameAssets) -> Option<HashMap<u16, Vec<[[f32; 4]; 3]>>> {
    let bytes = assets.try_read_bytes("bgcommon/nature/sky/ambient/skylight.amb")?;
    let parsed = match Amb::from_existing(Platform::Win32, &bytes) {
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
        let Some(slice) = db.samples.get(first..first + count) else {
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

fn populate_global_weather_presets(
    assets: &mut GameAssets,
    amb_cache: &mut HashMap<String, Option<ParsedAmbAll>>,
    env: &mut ZoneEnvironment,
) -> Vec<(usize, u16)> {
    let global_amb = env
        .amb_path
        .clone()
        .and_then(|path| load_amb_cached(assets, amb_cache, &path));
    let global_envb = env.envb_path.clone().and_then(|path| {
        let bytes = assets.try_read_bytes(&path)?;
        match Envb::from_existing(Platform::Win32, &bytes) {
            Ok(parsed) => Some((parsed, bytes)),
            Err(_) => {
                report_parse_failure!("invalid_envb");
                None
            }
        }
    });

    let envb_owners = global_envb
        .as_ref()
        .map(|(envb, _)| collect_envb_weather_owners(envb))
        .unwrap_or_default();
    let candidates = collect_zone_weather_candidates(&env.lvb_weather_ids, &envb_owners);
    let skylights = if !env.is_indoor_housing {
        load_skylight_database(assets)
    } else {
        None
    };

    if candidates.is_empty() {
        apply_fallback_global_env(
            global_amb.as_ref(),
            global_envb.as_ref(),
            skylights.as_ref(),
            env,
        );
        return candidates;
    }

    let mut presets = Vec::with_capacity(candidates.len());
    for &(slot, wid) in &candidates {
        let mut preset = match &global_envb {
            Some((envb, bytes)) => extract_weather_preset_from_envb(envb, bytes, slot, wid),
            None => ZoneWeatherPreset {
                slot,
                weather_id: wid,
                ..ZoneWeatherPreset::default()
            },
        };
        if let Some(amb) = &global_amb {
            preset.sky_vis_sh_l0 = amb.sky_vis_sh_l0;
            if let Some(slot_data) = amb.slot_or_fallback(slot) {
                preset.has_amb = true;
                preset.amb_keyframes = slot_data.amb_keyframes.clone();
                preset.ambient_sh_r = slot_data.ambient_sh_r;
                preset.ambient_sh_g = slot_data.ambient_sh_g;
                preset.ambient_sh_b = slot_data.ambient_sh_b;
            }
        }
        if let Some(db) = &skylights
            && preset.sky_set_id > 0
            && let Some(samples) = db.get(&preset.sky_set_id)
        {
            preset.sky_sh_samples = samples.clone();
            let noon = sample_sky_sh_from_slice(samples, 12.0);
            preset.sky_sh_r = noon.0;
            preset.sky_sh_g = noon.1;
            preset.sky_sh_b = noon.2;
        }
        presets.push(preset);
    }

    let initial_idx = presets
        .iter()
        .position(|p| p.weather_id == env.active_weather_id)
        .or_else(|| presets.iter().position(|p| p.weather_id == 2))
        .unwrap_or(0);
    let initial = presets[initial_idx].clone();
    env.weather_presets = presets;
    env.apply_weather_preset(&initial);
    candidates
}

fn apply_fallback_global_env(
    global_amb: Option<&ParsedAmbAll>,
    global_envb: Option<&(Envb, Vec<u8>)>,
    skylights: Option<&HashMap<u16, Vec<[[f32; 4]; 3]>>>,
    env: &mut ZoneEnvironment,
) {
    if let Some(amb) = global_amb {
        env.sky_vis_sh_l0 = amb.sky_vis_sh_l0;
        if let Some(slot_data) = amb.slot_or_fallback(env.active_weather_slot) {
            env.amb_keyframes = slot_data.amb_keyframes.clone();
            env.ambient_sh_r = slot_data.ambient_sh_r;
            env.ambient_sh_g = slot_data.ambient_sh_g;
            env.ambient_sh_b = slot_data.ambient_sh_b;
        }
    }
    let target_w = (env.active_weather_id != 0).then_some(env.active_weather_id);
    if let Some((envb, bytes)) = global_envb {
        apply_envb_for_weather(envb, target_w, env);
        patch_global_lighting_from_envb_bytes(bytes, target_w, env);
        if let Some(db) = skylights {
            let sky_id = envb
                .envs
                .iter()
                .flat_map(|e| &e.sections)
                .find(|s| {
                    target_w.is_none_or(|w| s.owner_id == u32::from(w)) && s.section_parameter != 0
                })
                .and_then(|s| u16::try_from(s.section_parameter).ok())
                .unwrap_or(0);
            if sky_id > 0
                && let Some(samples) = db.get(&sky_id)
            {
                env.sky_set_id = sky_id;
                env.sky_sh_samples = samples.clone();
                let noon = sample_sky_sh_from_slice(samples, 12.0);
                env.sky_sh_r = noon.0;
                env.sky_sh_g = noon.1;
                env.sky_sh_b = noon.2;
            }
        }
    }
}

fn build_sub_envb_for_candidates(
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

fn populate_env_spaces(
    assets: &mut GameAssets,
    amb_cache: &mut HashMap<String, Option<ParsedAmbAll>>,
    candidates: &[(usize, u16)],
    env: &mut ZoneEnvironment,
) {
    let unique_maps = env.unique_env_map_paths();
    let active_slot = env.active_weather_slot;
    let active_weather_id = env.active_weather_id;
    let mut sub_envb_cache: HashMap<String, Option<ZoneEnvironment>> = HashMap::new();

    for sp in &mut env.env_spaces {
        if sp.env_location_instance_id > 0
            && let Some(loc) = env
                .env_locations
                .iter()
                .find(|l| l.instance_id == sp.env_location_instance_id as u32)
        {
            if !loc.env_map_path.is_empty()
                && let Some(idx) = unique_maps.iter().position(|p| p == &loc.env_map_path)
            {
                sp.env_map_slice = idx as u32;
            }
            if !loc.amb_path.is_empty()
                && let Some(parsed) = load_amb_cached(assets, amb_cache, &loc.amb_path)
            {
                sp.sky_vis_sh_l0 = parsed.sky_vis_sh_l0;
                sp.amb_slots = parsed.slots.clone();
                if let Some(slot_data) = parsed.slot_or_fallback(active_slot) {
                    sp.ambient_sh_r = slot_data.ambient_sh_r;
                    sp.ambient_sh_g = slot_data.ambient_sh_g;
                    sp.ambient_sh_b = slot_data.ambient_sh_b;
                    sp.amb_keyframes = slot_data.amb_keyframes.clone();
                    sp.has_baked_amb = slot_data.has_data();
                }
            }
        }
        if !sp.envb_path.is_empty()
            && Some(&sp.envb_path) != env.envb_path.as_ref()
            && sp.envb_path.ends_with(".envb")
        {
            if !sub_envb_cache.contains_key(&sp.envb_path) {
                let loaded =
                    assets.try_read_bytes(&sp.envb_path).and_then(
                        |bytes| match Envb::from_existing(Platform::Win32, &bytes) {
                            Ok(envb) => Some(build_sub_envb_for_candidates(
                                &bytes,
                                &envb,
                                candidates,
                                active_weather_id,
                            )),
                            Err(_) => {
                                report_parse_failure!("invalid_sub_envb");
                                None
                            }
                        },
                    );
                sub_envb_cache.insert(sp.envb_path.clone(), loaded);
            }
            if let Some(sub) = sub_envb_cache.get(&sp.envb_path).and_then(|v| v.as_ref()) {
                sp.envb_override = Some(Box::new(sub.clone()));
            }
        }
    }
}

fn read_territory_lvb(assets: &mut GameAssets, bg_name: &str, env: &mut ZoneEnvironment) {
    // 1. Derive .lvb path from TerritoryType.Bg (e.g. "ffxiv/hou_xx/ind/h1i3/level/h1i3")
    let trimmed = normalize_path(bg_name);
    // The housing LVB family uses the ind directory for room layouts and hou for wards.
    env.is_indoor_housing = trimmed.split('/').nth(2) == Some("ind");
    let base = trimmed.strip_suffix(".lvb").unwrap_or(&trimmed);
    let lvb_path = format!("bg/{base}.lvb");
    if let Some(lvb_bytes) = assets.try_read_bytes(&lvb_path) {
        if let Some(general) = super::layout::lvb_general(&lvb_bytes) {
            env.lvb_weather_ids = super::layout::weather_ids(general);
            env.lvb_environment = super::LvbEnvironment::from_general(general);
        }
        if let Some(slot) = env.lvb_weather_ids.iter().position(|&w| w == 2) {
            env.active_weather_slot = slot;
            env.active_weather_id = 2;
        } else if let Some(slot) = env.lvb_weather_ids.iter().position(|&w| w != 0) {
            env.active_weather_slot = slot;
            env.active_weather_id = env.lvb_weather_ids[slot];
        }
        match Lvb::from_existing(Platform::Win32, &lvb_bytes) {
            Ok(lvb) => {
                for sec in &lvb.sections {
                    let path = normalize_path(&sec.general.lcb_path.value);
                    if env.light_clip_path.is_none() && !path.is_empty() {
                        env.light_clip_path = Some(path);
                    }
                    for sp in &sec.general.env_spaces {
                        let p = normalize_path(&sp.envb_path.value);
                        if !p.is_empty() {
                            if env.envb_path.is_none() {
                                env.envb_path = Some(p.clone());
                            }
                            env.env_spaces.push(ZoneEnvSpace {
                                envb_path: p,
                                index: sp.index,
                                env_location_instance_id: sp.env_location_instance_id,
                                half_extents: Vec3::splat(f32::INFINITY),
                                shape: 0,
                                ..ZoneEnvSpace::default()
                            });
                        }
                    }
                }
            }
            Err(_) => {
                report_parse_failure!("invalid_lvb");
            }
        }
    }
}

fn collect_environment_locations(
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
