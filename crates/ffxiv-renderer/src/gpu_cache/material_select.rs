use crate::assets::mtrl::MtrlFile;
use crate::assets::shpk::{
    NodePass, PASS_G_SEMITRANSPARENCY, PASS_LIGHTING_SEMITRANSPARENCY, PASS_WATER, ShpkPackage,
    WATER_KEY_GET_RLR, WATER_VAL_RLR_ON, build_bg_scene_overrides,
};

pub(super) struct SelectedMaterialPasses {
    pub primary: NodePass,
    pub g_semi: Option<NodePass>,
    pub l_semi: Option<NodePass>,
    pub rlr: Option<NodePass>,
}

pub(super) fn shpk_full_path(shpk_name: &str) -> String {
    if shpk_name.starts_with("shader/") {
        shpk_name.to_string()
    } else {
        format!("shader/sm5/shpk/{shpk_name}")
    }
}

pub(super) fn select_material_passes(
    pkg: &ShpkPackage,
    mtrl: &MtrlFile,
    shpk_path: &str,
    enable_dither: bool,
    movable: bool,
) -> Option<SelectedMaterialPasses> {
    let is_water = shpk_path.ends_with("water.shpk");
    let is_lightshaft = shpk_path.ends_with("lightshaft.shpk");
    let is_decal = shpk_path.ends_with("bgdecal.shpk");
    let subview_main = [
        crate::assets::xiv_crc("Default"),
        crate::assets::xiv_crc("SUB_VIEW_MAIN"),
    ];
    let primary = if is_water {
        pkg.select_pass_by_id(&[], &mtrl.shader_keys, PASS_WATER)
            .or_else(|| pkg.select_main_pass(&mtrl.shader_keys))
    } else if !is_lightshaft && !is_decal && (mtrl.has_additional_data || enable_dither || movable)
    {
        let mut attempts: Vec<(bool, bool, bool)> = Vec::with_capacity(6);
        if mtrl.has_additional_data {
            attempts.push((true, enable_dither, movable));
        }
        attempts.push((false, enable_dither, movable));
        if enable_dither && movable {
            attempts.push((false, false, movable));
            attempts.push((false, enable_dither, false));
        }
        if mtrl.has_additional_data && (enable_dither || movable) {
            attempts.push((true, false, false));
        }
        if enable_dither || movable {
            attempts.push((false, false, false));
        }

        let mut chosen = None;
        for (par, dit, mov) in attempts {
            let ov = build_bg_scene_overrides(mtrl.data_flags, par, dit, mov);
            if pkg
                .select_node_with_scene_keys(&ov, &mtrl.shader_keys, subview_main)
                .is_some()
            {
                chosen = pkg.select_main_pass_with_scene_keys(&ov, &mtrl.shader_keys);
                if chosen.is_some() {
                    break;
                }
            }
        }
        chosen.or_else(|| pkg.select_main_pass(&mtrl.shader_keys))
    } else {
        pkg.select_main_pass(&mtrl.shader_keys)
    }?;
    let (g_semi, l_semi, rlr) = if is_water {
        (
            pkg.select_pass_by_id(&[], &mtrl.shader_keys, PASS_G_SEMITRANSPARENCY),
            pkg.select_pass_by_id(&[], &mtrl.shader_keys, PASS_LIGHTING_SEMITRANSPARENCY),
            pkg.select_pass_by_id(
                &[(WATER_KEY_GET_RLR, WATER_VAL_RLR_ON)],
                &mtrl.shader_keys,
                PASS_WATER,
            ),
        )
    } else {
        (None, None, None)
    };
    Some(SelectedMaterialPasses {
        primary,
        g_semi,
        l_semi,
        rlr,
    })
}

pub(super) fn extract_water_refraction_color(cb_bytes: &[u8]) -> [f32; 3] {
    // Verified `water.shpk PS[2]`: refraction/tint RGB resides at byte offset 128..140 (`cb0[8].xyz`).
    if let Some(slice) = cb_bytes.get(128..140) {
        let r = f32::from_le_bytes(slice[0..4].try_into().unwrap_or([0; 4]));
        let g = f32::from_le_bytes(slice[4..8].try_into().unwrap_or([0; 4]));
        let b = f32::from_le_bytes(slice[8..12].try_into().unwrap_or([0; 4]));
        if r.is_finite() && g.is_finite() && b.is_finite() && r.max(g).max(b) > 0.02 {
            return [r.clamp(0.05, 1.5), g.clamp(0.05, 1.5), b.clamp(0.05, 1.5)];
        }
    }
    [0.55, 0.78, 0.88]
}

pub(super) fn extract_decal_material_params(cb_bytes: &[u8]) -> ([f32; 4], [f32; 4], [f32; 4]) {
    let read_f32_at = |off: usize| -> Option<f32> {
        let s = cb_bytes.get(off..off + 4)?;
        let v = f32::from_le_bytes(s.try_into().ok()?);
        v.is_finite().then_some(v)
    };
    let u_offset = read_f32_at(0).unwrap_or(0.0).clamp(-4.0, 4.0);
    let alpha_clip = read_f32_at(4)
        .filter(|&v| v > 0.01 && v < 0.99)
        .unwrap_or(0.5);
    (
        [u_offset, 1.0, 1.0, alpha_clip],
        [1.0, 1.0, 1.0, 128.0],
        [0.0; 4],
    )
}
