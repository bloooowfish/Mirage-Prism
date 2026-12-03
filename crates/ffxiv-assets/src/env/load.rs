use super::apply_envb_for_weather;
use super::lighting_keys::patch_global_lighting_from_envb_bytes;
use super::parse::{
    ParsedAmbAll, build_sub_envb_for_candidates, collect_environment_locations,
    parse_amb_all_bytes, parse_skylight_database_bytes, report_parse_failure,
};
use super::sample::sample_sky_sh_from_slice;
use super::weather::{
    collect_envb_weather_owners, collect_zone_weather_candidates, extract_weather_preset_from_envb,
};
use super::{ZoneEnvSpace, ZoneEnvironment, ZoneWeatherPreset};
use crate::assets::{GameAssets, normalize_path};
use glam::Vec3;
use physis::envb::Envb;
use physis::lgb::Lgb;
use physis::lvb::Lvb;
use physis::{Platform, ReadableFile};
use std::collections::HashMap;
use std::sync::Arc;

type SkylightDb = HashMap<u16, Vec<[[f32; 4]; 3]>>;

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

fn load_skylight_database(assets: &mut GameAssets) -> Option<Arc<SkylightDb>> {
    if let Some(cached) = assets.cached_skylight_db() {
        return cached.cloned();
    }
    let parsed = assets
        .try_read_bytes("bgcommon/nature/sky/ambient/skylight.amb")
        .and_then(|bytes| parse_skylight_database_bytes(&bytes))
        .map(Arc::new);
    assets.set_skylight_db_cache(parsed.clone());
    parsed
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
            skylights.as_deref(),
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
        .position(|p| p.weather_id == env.active.weather_id)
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
        env.active.sky_vis_sh_l0 = amb.sky_vis_sh_l0;
        if let Some(slot_data) = amb.slot_or_fallback(env.active.slot) {
            env.active.amb_keyframes = slot_data.amb_keyframes.clone();
            env.active.ambient_sh_r = slot_data.ambient_sh_r;
            env.active.ambient_sh_g = slot_data.ambient_sh_g;
            env.active.ambient_sh_b = slot_data.ambient_sh_b;
        }
    }
    let target_w = (env.active.weather_id != 0).then_some(env.active.weather_id);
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
                env.active.sky_set_id = sky_id;
                env.active.sky_sh_samples = samples.clone();
                let noon = sample_sky_sh_from_slice(samples, 12.0);
                env.active.sky_sh_r = noon.0;
                env.active.sky_sh_g = noon.1;
                env.active.sky_sh_b = noon.2;
            }
        }
    }
}

fn populate_env_spaces(
    assets: &mut GameAssets,
    amb_cache: &mut HashMap<String, Option<ParsedAmbAll>>,
    candidates: &[(usize, u16)],
    env: &mut ZoneEnvironment,
) {
    let unique_maps = env.unique_env_map_paths();
    let active_slot = env.active.slot;
    let active_weather_id = env.active.weather_id;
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
            env.active.slot = slot;
            env.active.weather_id = 2;
        } else if let Some(slot) = env.lvb_weather_ids.iter().position(|&w| w != 0) {
            env.active.slot = slot;
            env.active.weather_id = env.lvb_weather_ids[slot];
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
