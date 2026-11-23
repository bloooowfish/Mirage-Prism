#[test]
fn water_param_cb_size_and_layout() {
    let bytes = crate::renderer::pack_water_parameter(1280.0, 720.0, 2.5);
    assert_eq!(bytes.len(), 304);
    let floats: &[[f32; 4]] = bytemuck::cast_slice(&bytes);
    assert_eq!(floats.len(), 19);
    assert!((floats[0][0] - 2.5).abs() < 1e-6);
    assert!((floats[3][0] - 1280.0).abs() < 1e-6);
    assert!((floats[3][1] - 720.0).abs() < 1e-6);
    assert!((floats[3][2] - (1.0 / 1280.0)).abs() < 1e-6);
    assert!((floats[3][3] - (1.0 / 720.0)).abs() < 1e-6);
    assert_eq!(floats[18], [1.0, 1.0, 1.0, 1.0]);
}

#[test]
fn r18_multi_envspace_64_obb_sort_and_pack() {
    use glam::{Mat4, Vec3};

    use crate::assets::env::{GlobalLightingKey, ZoneEnvSpace, ZoneEnvironment};
    use crate::renderer::pack_ambient_param_array_multi;

    let mut sub_env = ZoneEnvironment {
        lighting_keys: vec![GlobalLightingKey {
            time_sec: 43200.0,
            sunlight_rgb: [0.8, 0.6, 0.4],
            sunlight_intensity: 2.0,
            moonlight_rgb: [0.1, 0.1, 0.2],
            moonlight_intensity: 0.2,
            ambient_scale: 2.4,
            ambient_saturation: 0.8,
            ambient_attenuation: 0.0,
            extra_ambient_rgb: [0.0; 3],
            extra_ambient_intensity: 0.0,
            extra_ambient_weight: 0.5,
            extra_param: 1.0,
            param0: 50.0,
            param1: 0.01,
            hue_shift: 0.5,
        }],
        ..ZoneEnvironment::default()
    };
    sub_env.ambient_scale = 2.4;

    let mut env_spaces = Vec::with_capacity(70);
    for i in 0..70u32 {
        env_spaces.push(ZoneEnvSpace {
            envb_path: format!("room_{i}.envb"),
            index: i as i32,
            env_location_instance_id: (i + 1) as i32,
            priority: ((i * 7) % 50) as u8,
            effective_range: 1.5,
            center: Vec3::new(i as f32 * 0.2, 0.0, 0.0),
            rotation: [0.0, (i as f32) * 0.05, 0.0],
            half_extents: Vec3::new(4.0 + (i % 5) as f32, 3.0, 4.0),
            shape: ((i % 3) + 1) as i32,
            ambient_sh_r: [0.0, 0.0, 0.0, 0.2 + i as f32 * 0.01],
            ambient_sh_g: [0.0, 0.0, 0.0, 0.2],
            ambient_sh_b: [0.0, 0.0, 0.0, 0.2],
            has_baked_amb: true,
            env_map_slice: i % 4,
            envb_override: if i == 69 {
                Some(Box::new(sub_env.clone()))
            } else {
                None
            },
            ..ZoneEnvSpace::default()
        });
    }
    let zone = ZoneEnvironment {
        env_spaces,
        ..ZoneEnvironment::default()
    };
    let eval = zone.evaluate(12.0);
    let buf = pack_ambient_param_array_multi(
        &zone,
        &eval,
        Mat4::IDENTITY,
        1.0,
        &crate::renderer::gpu_cache::EnvSlicePlan::from_loaded([true; 4]),
        2,
        12.0,
    );

    let param_num = u32::from_le_bytes(buf[0..4].try_into().unwrap());
    assert_eq!(param_num, 64, "expected 63 finite OBBs + 1 fallback = 64");

    let mut prev_prio = f32::INFINITY;
    for slot in 0..63usize {
        let base_row = 4 + slot * 12;
        let off = (base_row + 10) * 16;
        let prio = f32::from_le_bytes(buf[off + 8..off + 12].try_into().unwrap());
        let env_type = u32::from_le_bytes(buf[off + 12..off + 16].try_into().unwrap());
        assert!(
            (1..=3).contains(&env_type),
            "finite OBB slot {slot} invalid shape {env_type}"
        );
        assert!(
            prio <= prev_prio + 1e-6,
            "slot {slot} priority {prio} not descending after {prev_prio}"
        );
        prev_prio = prio;
    }

    let fb_off = (4 + 63 * 12 + 10) * 16;
    let fb_type = u32::from_le_bytes(buf[fb_off + 12..fb_off + 16].try_into().unwrap());
    assert_eq!(
        fb_type, 0,
        "final slot paramNum-1 must be global envSpaceType=0"
    );

    let eval_in = zone.evaluate_at(12.0, Vec3::new(69.0 * 0.2, 0.0, 0.0));
    assert!(
        eval_in.ambient_scale > eval.ambient_scale + 0.5,
        "expected camera-in-OBB .envb blend to raise ambient_scale: base={} in={}",
        eval.ambient_scale,
        eval_in.ambient_scale
    );
}

#[test]
fn water_ambient_single_cb_160b_layout() {
    use crate::assets::env::{GlobalLightingKey, ZoneEnvironment};
    use crate::renderer::{pack_ambient_param_array, pack_ambient_param_single};
    use glam::Mat4;

    let key = GlobalLightingKey {
        time_sec: 43200.0,
        sunlight_rgb: [0.8, 0.6, 0.4],
        sunlight_intensity: 2.0,
        moonlight_rgb: [0.1, 0.1, 0.2],
        moonlight_intensity: 0.2,
        ambient_scale: 1.5,
        ambient_saturation: 0.8,
        ambient_attenuation: 0.0,
        extra_ambient_rgb: [0.6, 0.5, 0.4],
        extra_ambient_intensity: 1.2,
        extra_ambient_weight: 0.5,
        extra_param: 1.0,
        param0: 50.0,
        param1: 0.01,
        hue_shift: 0.5,
    };
    let indoor_zone = ZoneEnvironment {
        is_indoor_housing: true,
        ambient_scale: 1.5,
        sky_vis_sh_l0: 0.75,
        lighting_keys: vec![key],
        ..ZoneEnvironment::default()
    };
    let outdoor_zone = ZoneEnvironment {
        is_indoor_housing: false,
        ambient_scale: 1.5,
        sky_vis_sh_l0: 0.75,
        lighting_keys: vec![key],
        ..ZoneEnvironment::default()
    };
    let indoor_eval = indoor_zone.evaluate(12.0);
    let outdoor_eval = outdoor_zone.evaluate(12.0);

    let indoor_bytes =
        pack_ambient_param_single(&indoor_zone, &indoor_eval, Mat4::IDENTITY, 1.0, true, 2);
    let outdoor_bytes =
        pack_ambient_param_single(&outdoor_zone, &outdoor_eval, Mat4::IDENTITY, 1.0, true, 2);
    assert_eq!(indoor_bytes.len(), 160);
    assert_eq!(outdoor_bytes.len(), 160);

    let read_f32 = |buf: &[u8], row: usize, col: usize| -> f32 {
        let off = row * 16 + col * 4;
        f32::from_le_bytes(buf[off..off + 4].try_into().unwrap())
    };

    // No 64B header: row 3.w holds shRecipScale > 0 and row 5.z holds bakeLightRate.
    assert!(read_f32(&indoor_bytes, 3, 3) > 0.0);
    assert!(read_f32(&outdoor_bytes, 3, 3) > 0.0);
    assert_eq!(read_f32(&indoor_bytes, 5, 2), 0.0);
    assert_eq!(read_f32(&outdoor_bytes, 5, 2), 1.0);
    assert_eq!(read_f32(&indoor_bytes, 5, 3), 2.0);
    assert_eq!(read_f32(&outdoor_bytes, 5, 3), 2.0);

    // skySh lives at rows 6..9 and skyShRecipScale at row 9.x, matching ambient array header rows 1..4 & 0.y.
    let arr = pack_ambient_param_array(&outdoor_zone, &outdoor_eval, Mat4::IDENTITY, 1.0, true);
    assert_eq!(&outdoor_bytes[96..144], &arr[16..64]);
    let arr_sky_recip = f32::from_le_bytes(arr[4..8].try_into().unwrap());
    assert!(arr_sky_recip > 0.0);
    assert_eq!(read_f32(&outdoor_bytes, 9, 0), arr_sky_recip);
    let expected_inv_amb = 1.0 / outdoor_eval.ambient_scale.max(0.01);
    assert!((read_f32(&outdoor_bytes, 9, 3) - expected_inv_amb).abs() < 1e-5);
}
