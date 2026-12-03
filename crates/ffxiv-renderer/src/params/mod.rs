mod directional_shadow;
mod lighting;
mod water_env;

pub(super) use directional_shadow::{
    DirShadowContext, compute_directional_shadow_plan, compute_shadow_matrices_from_focus,
    pack_csm_resolve_param, pack_directional_shadow_param,
};
pub use lighting::{
    LocalLightPackCamera, pack_ambient_param_array_multi, pack_ambient_param_single,
    pack_decal_parameter_ex, pack_fake_specular_param, pack_local_light_param_with_slot,
};
pub(super) use lighting::{compute_light_scissor, pack_directional_light_param};
#[cfg(test)]
pub use lighting::{pack_ambient_param_array, pack_decal_parameter, pack_local_light_param};
pub use water_env::{
    ScissorRect, pack_ambient_extra_water, pack_caustics_material_param,
    pack_water_parameter_dynamic, pack_waving_param, pack_wetness_param,
};
#[cfg(test)]
pub use water_env::{pack_water_parameter, pack_water_parameter_ex};

#[cfg(test)]
mod tests {
    pub mod logic {
        use super::super::pack_ambient_extra_water;
        use crate::assets::env::ZoneEnvironment;
        use bytemuck::cast_slice;
        use glam::{Mat4, Vec3};

        fn unpack_rows(bytes: &[u8; 64]) -> [[f32; 4]; 4] {
            let floats: &[f32] = cast_slice(bytes);
            [
                [floats[0], floats[1], floats[2], floats[3]],
                [floats[4], floats[5], floats[6], floats[7]],
                [floats[8], floats[9], floats[10], floats[11]],
                [floats[12], floats[13], floats[14], floats[15]],
            ]
        }

        #[test]
        fn ambient_extra_water_sun_params_and_view_transform() {
            let mut env = ZoneEnvironment::default().evaluate(12.0);
            env.is_day = true;
            env.sun_dir = Vec3::new(0.0, 0.6, 0.8);
            env.key_light_intensity = 1.2;
            env.dir_light_color_sq = [0.9, 0.8, 0.6];

            // Rotate +Z into +X around Y (90 deg CCW): (0, 0.6, 0.8) -> (0.8, 0.6, 0).
            let view = Mat4::from_rotation_y(std::f32::consts::FRAC_PI_2);
            let rows = unpack_rows(&pack_ambient_extra_water(view, &env));

            assert!((rows[0][0] - 0.8).abs() < 1e-5);
            assert!((rows[0][1] - 0.6).abs() < 1e-5);
            assert!(rows[0][2].abs() < 1e-5);
            assert_eq!(rows[0][3], 0.75);
            assert_eq!(rows[1], [0.9, 0.8, 0.6, 6.0]);
            assert_eq!(rows[2], [5.0, 1500.0, -4.0, -1499.0]);
            assert!((rows[3][0] - (1.0 - 0.5 * 0.36)).abs() < 1e-6);
            assert_eq!(&rows[3][1..4], &[0.0, 0.0, 0.0]);
        }

        #[test]
        fn ambient_extra_water_moon_params() {
            let mut env = ZoneEnvironment::default().evaluate(0.0);
            env.is_day = false;
            env.sun_dir = Vec3::new(0.0, 0.5, -0.866_025_4);
            env.key_light_intensity = 0.4;
            env.dir_light_color_sq = [0.12, 0.16, 0.24];

            let rows = unpack_rows(&pack_ambient_extra_water(Mat4::IDENTITY, &env));

            assert_eq!(rows[0][3], 0.25);
            assert_eq!(rows[1], [0.12, 0.16, 0.24, 3.0]);
            assert_eq!(rows[2], [5.0, 750.0, -4.0, -749.0]);
            assert!((rows[3][0] - 0.875).abs() < 1e-5);
        }

        #[test]
        fn ambient_extra_water_indoor_zeros_color_and_uses_sun_params() {
            let mut env = ZoneEnvironment::default().evaluate(0.0);
            env.is_day = false;
            env.sun_dir = Vec3::Y;
            env.key_light_intensity = 0.0;
            env.dir_light_color_sq = [0.0; 3];

            let rows = unpack_rows(&pack_ambient_extra_water(Mat4::IDENTITY, &env));

            assert_eq!(rows[0], [0.0, 1.0, 0.0, 0.75]);
            assert_eq!(rows[1], [0.0, 0.0, 0.0, 6.0]);
            assert_eq!(rows[2], [5.0, 1500.0, -4.0, -1499.0]);
            assert!((rows[3][0] - 0.5).abs() < 1e-6);
        }
    }
}
