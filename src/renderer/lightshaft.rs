use crate::assets::env::EvaluatedEnv;
use crate::scene::SceneLight;
use glam::Vec3;

use super::omni_shadow::compute_plane_skew;

pub(crate) fn shaft_lighting(
    directional: bool,
    emitter: Option<&SceneLight>,
    environment: &EvaluatedEnv,
) -> Option<(Vec3, [f32; 3])> {
    // Retail VS[0] never reads the ray. Its material tint and mesh alpha remain active.
    if !directional {
        return Some((Vec3::Z, [1.0; 3]));
    }
    if !environment.is_day {
        return None;
    }
    let ray = if let Some(light) = emitter {
        let (_, ray, incidence, _) = compute_plane_skew(light, environment);
        if !light.visible || incidence <= 0.001 {
            return None;
        }
        ray
    } else {
        // Some directional shafts (e.g. mk1327) have no Flat. VS[1] evaluates the
        // transformed material axis against this world ray and applies saturate(dot)^2.
        (-environment.sun_dir).try_normalize()?
    };
    let daylight = environment.daylight_factor.clamp(0.0, 1.0);
    let mut color = [
        0.16 + 0.84 * daylight,
        0.24 + 0.69 * daylight,
        0.40 + 0.40 * daylight,
    ];
    let gain = 0.06 + 0.34 * daylight;
    for (channel, output) in color.iter_mut().enumerate() {
        *output *= gain;
        if environment.lightshaft_present {
            *output *=
                environment.lightshaft_color[channel] * environment.lightshaft_scale.max(0.0);
        }
    }
    Some((ray, color))
}
