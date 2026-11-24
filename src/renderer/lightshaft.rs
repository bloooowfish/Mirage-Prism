use crate::assets::env::EvaluatedEnv;
use crate::scene::SceneLight;
use glam::Vec3;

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
    // Retail `0x1402AE910`: `cb3[0].xyz` = unclamped celestial light ray (`EnvManager + 1680`),
    // `cb3[1].xyz` = `EnvManager + 1280` (`dir_light_color_sq * horizon_fade`).
    let ray = environment.celestial_light_ray.try_normalize()?;
    if let Some(light) = emitter {
        let win_z = light.world.z_axis.truncate().normalize_or(Vec3::Z);
        if !light.visible || win_z.dot(ray) <= 0.001 {
            return None;
        }
    }
    let horizon_fade = (ray.y.abs() / 0.01).clamp(0.0, 1.0);
    let color = [
        environment.dir_light_color_sq[0] * horizon_fade,
        environment.dir_light_color_sq[1] * horizon_fade,
        environment.dir_light_color_sq[2] * horizon_fade,
    ];
    Some((ray, color))
}
