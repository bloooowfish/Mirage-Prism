use super::apply_envb_for_weather;
use super::lighting_keys::patch_global_lighting_from_envb_bytes;
use super::{AmbKeyframe, DAY_SECONDS, ZoneEnvLocation, ZoneEnvSpace, ZoneEnvironment};
use crate::assets::{GameAssets, normalize_path, read_i32, read_u16};
use glam::Vec3;
use physis::amb::{Amb, AmbSubType, SecondOrderSphericalHarmonics};
use physis::envb::Envb;
use physis::layer::LayerEntryData;
use physis::lgb::Lgb;
use physis::lvb::Lvb;
use physis::{Platform, ReadableFile};
use std::collections::HashMap;

/// Extracts `u16[32]` weather IDs from raw `.lvb` `ScnGeneralSection.weather_ids_offset`.
pub fn extract_lvb_weather_ids_u16(lvb_bytes: &[u8]) -> [u16; 32] {
    let mut ids = [0u16; 32];
    if lvb_bytes.len() < 0x54
        || lvb_bytes.get(0..4) != Some(b"LVB1")
        || lvb_bytes.get(12..16) != Some(b"SCN1")
    {
        return ids;
    }
    let Ok(off_gen) = read_i32(lvb_bytes, 12 + 16) else {
        return ids;
    };
    let Some(gen_pos) = (12 + 8usize).checked_add_signed(off_gen as isize) else {
        return ids;
    };
    let Ok(w_off) = read_i32(lvb_bytes, gen_pos + 64) else {
        return ids;
    };
    let Some(w_pos) = gen_pos.checked_add_signed(w_off as isize) else {
        return ids;
    };
    for (i, slot) in ids.iter_mut().enumerate() {
        if let Ok(v) = read_u16(lvb_bytes, w_pos + i * 2) {
            *slot = v;
        } else {
            break;
        }
    }
    ids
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
struct ParsedAmb {
    amb_keyframes: Vec<AmbKeyframe>,
    ambient_sh_r: [f32; 4],
    ambient_sh_g: [f32; 4],
    ambient_sh_b: [f32; 4],
    sky_vis_sh_l0: f32,
}

fn parse_amb_bytes(
    amb_path: &str,
    amb_bytes: &[u8],
    active_weather_slot: usize,
) -> Option<ParsedAmb> {
    let amb = match Amb::from_existing(Platform::Win32, amb_bytes) {
        Ok(a) => a,
        Err(err) => {
            eprintln!("[env] warning: failed parsing AMB {amb_path}: {err:?}");
            return None;
        }
    };
    let mut out = ParsedAmb {
        amb_keyframes: Vec::new(),
        ambient_sh_r: [0.0; 4],
        ambient_sh_g: [0.0; 4],
        ambient_sh_b: [0.0; 4],
        sky_vis_sh_l0: 0.0,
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
            let chosen = aw
                .entries
                .get(active_weather_slot)
                .filter(|list| !list.is_empty())
                .or_else(|| aw.entries.iter().find(|list| !list.is_empty()));
            if let Some(list) = chosen {
                for kf in list {
                    if let (Some(r), Some(g), Some(b)) = (
                        sh_to_dot_vec(&kf.ambient_light.red),
                        sh_to_dot_vec(&kf.ambient_light.green),
                        sh_to_dot_vec(&kf.ambient_light.blue),
                    ) {
                        out.amb_keyframes.push(AmbKeyframe {
                            time_sec: kf.time_of_day.rem_euclid(DAY_SECONDS),
                            rgb: [r, g, b],
                        });
                    }
                }
                out.amb_keyframes
                    .sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
                if let Some(first) = out.amb_keyframes.first() {
                    out.ambient_sh_r = first.rgb[0];
                    out.ambient_sh_g = first.rgb[1];
                    out.ambient_sh_b = first.rgb[2];
                }
            }
        }
        AmbSubType::SkylightSkySetDatabase(db) => {
            if let Some(sample) = db.samples.first() {
                if let Some(r) = sh_to_dot_vec(&sample.ambient_light.red) {
                    out.ambient_sh_r = r;
                }
                if let Some(g) = sh_to_dot_vec(&sample.ambient_light.green) {
                    out.ambient_sh_g = g;
                }
                if let Some(b) = sh_to_dot_vec(&sample.ambient_light.blue) {
                    out.ambient_sh_b = b;
                }
            }
        }
    }
    Some(out)
}

fn load_amb_cached(
    assets: &mut GameAssets,
    amb_cache: &mut HashMap<String, Option<ParsedAmb>>,
    path: &str,
    active_slot: usize,
) -> Option<ParsedAmb> {
    if let Some(cached) = amb_cache.get(path) {
        return cached.clone();
    }
    let parsed = assets
        .try_read_bytes(path)
        .and_then(|bytes| parse_amb_bytes(path, &bytes, active_slot));
    amb_cache.insert(path.to_string(), parsed.clone());
    parsed
}

/// Loads territory `.lvb` -> `.envb` and `.lgb` `EnvLocation` (`.amb` + cubemap `.tex`).
pub fn load_zone_environment(assets: &mut GameAssets, bg_name: &str, lgb: &Lgb) -> ZoneEnvironment {
    let mut env = ZoneEnvironment::default();

    read_territory_lvb(assets, bg_name, &mut env);

    collect_environment_locations(lgb, &mut env);

    // 3. Parse baked .amb spherical harmonics for active LVB weather slot (deduplicated per path)
    let mut amb_cache: HashMap<String, Option<ParsedAmb>> = HashMap::new();
    let active_slot = env.active_weather_slot;
    if let Some(amb_path) = env.amb_path.clone()
        && let Some(parsed) = load_amb_cached(assets, &mut amb_cache, &amb_path, active_slot)
    {
        env.sky_vis_sh_l0 = parsed.sky_vis_sh_l0;
        if !parsed.amb_keyframes.is_empty() {
            env.amb_keyframes = parsed.amb_keyframes;
            env.ambient_sh_r = parsed.ambient_sh_r;
            env.ambient_sh_g = parsed.ambient_sh_g;
            env.ambient_sh_b = parsed.ambient_sh_b;
        } else if parsed.ambient_sh_r != [0.0; 4]
            || parsed.ambient_sh_g != [0.0; 4]
            || parsed.ambient_sh_b != [0.0; 4]
        {
            env.ambient_sh_r = parsed.ambient_sh_r;
            env.ambient_sh_g = parsed.ambient_sh_g;
            env.ambient_sh_b = parsed.ambient_sh_b;
        }
    }

    // 4. Parse global .envb timelines filtered by active LVB weather ID
    let target_w = (env.active_weather_id != 0).then_some(env.active_weather_id);
    if let Some(envb_path) = env.envb_path.clone()
        && let Some(envb_bytes) = assets.try_read_bytes(&envb_path)
    {
        match Envb::from_existing(Platform::Win32, &envb_bytes) {
            Ok(envb) => {
                apply_envb_for_weather(&envb, target_w, &mut env);
                patch_global_lighting_from_envb_bytes(&envb_bytes, target_w, &mut env);
            }
            Err(err) => {
                eprintln!("[env] warning: failed parsing ENVB {envb_path}: {err:?}");
            }
        }
    }

    // 5. Resolve per-EnvSpace linked EnvLocation (.amb + reflection slice) & optional .envb override
    let unique_maps = env.unique_env_map_paths();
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
                && let Some(parsed) =
                    load_amb_cached(assets, &mut amb_cache, &loc.amb_path, active_slot)
            {
                sp.ambient_sh_r = parsed.ambient_sh_r;
                sp.ambient_sh_g = parsed.ambient_sh_g;
                sp.ambient_sh_b = parsed.ambient_sh_b;
                sp.amb_keyframes = parsed.amb_keyframes;
                sp.sky_vis_sh_l0 = parsed.sky_vis_sh_l0;
                sp.has_baked_amb = !sp.amb_keyframes.is_empty()
                    || sp.ambient_sh_r != [0.0; 4]
                    || sp.ambient_sh_g != [0.0; 4]
                    || sp.ambient_sh_b != [0.0; 4];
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
                            Ok(envb) => {
                                let mut sub = ZoneEnvironment::default();
                                apply_envb_for_weather(&envb, target_w, &mut sub);
                                patch_global_lighting_from_envb_bytes(&bytes, target_w, &mut sub);
                                Some(sub)
                            }
                            Err(err) => {
                                eprintln!(
                                    "[env] warning: failed parsing sub-ENVB {}: {err:?}",
                                    sp.envb_path
                                );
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

    env
}

fn read_territory_lvb(assets: &mut GameAssets, bg_name: &str, env: &mut ZoneEnvironment) {
    // 1. Derive .lvb path from TerritoryType.Bg (e.g. "ffxiv/hou_xx/ind/h1i3/level/h1i3")
    let trimmed = normalize_path(bg_name);
    // The housing LVB family uses the ind directory for room layouts and hou for wards.
    env.is_indoor_housing = trimmed.split('/').nth(2) == Some("ind");
    let base = trimmed.strip_suffix(".lvb").unwrap_or(&trimmed);
    let lvb_path = format!("bg/{base}.lvb");
    if let Some(lvb_bytes) = assets.try_read_bytes(&lvb_path) {
        env.lvb_weather_ids = super::extract_lvb_weather_ids_u16(&lvb_bytes);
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
            Err(err) => {
                eprintln!("[env] warning: failed parsing LVB {lvb_path}: {err:?}");
            }
        }
    }
}

fn collect_environment_locations(lgb: &Lgb, env: &mut ZoneEnvironment) {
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
