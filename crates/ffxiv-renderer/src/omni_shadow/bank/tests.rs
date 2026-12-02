use super::*;

fn fade_test_light(pos: Vec3, range: f32) -> SceneLight {
    SceneLight {
        shape: SceneLightShape::Point,
        position: pos,
        direction: Vec3::NEG_Y,
        world: Mat4::from_translation(pos),
        root_world: Mat4::from_translation(pos),
        world_scale: 1.0,
        base_color_linear: [1.0; 3],
        color_linear: [1.0; 3],
        intensity: 1.0,
        falloff_type: crate::scene::LightFalloffType::Linear,
        range_rate: 1.0,
        effective_range: range,
        attenuation_scale: 1.0,
        spot_angle_deg: 0.0,
        spot_cone_falloff_deg: 0.0,
        flat_skew_rad: [0.0; 2],
        specular_enabled: false,
        bg_shadow_enabled: true,
        char_shadow_enabled: true,
        from_furniture: false,
        owner_furniture_id: None,
        owner: crate::scene::OwnerTag::WORLD,
        is_chandelier: false,
        base_visible: true,
        base_light_active: true,
        editor_hidden: false,
        visible: true,
        anim_seed: 0,
        anim_chain: Vec::new(),
        texture_path: None,
        follows_directional_light: false,
        ssao_omnishadows: true,
        shadow_plane_near: 0.1,
        clip_bounds: Default::default(),
        plane_extents: [1.0, 1.0],
    }
}

fn fade_test_bank_and_lights() -> Result<(
    OmniShadowBank,
    Vec<SceneLight>,
    EvaluatedEnv,
    impl ShadowWriter,
)> {
    use crate::assets::env::ZoneEnvironment;
    use crate::renderer::d3d_helpers::create_black_cube_array_srv;
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0};
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_CREATE_DEVICE_FLAG, D3D11_SDK_VERSION, D3D11CreateDevice,
    };

    struct NoopWriter {
        device: ID3D11Device,
    }
    impl ShadowWriter for NoopWriter {
        fn create_target(&self, size: u32) -> Result<ShadowTexture> {
            create_depth_target(&self.device, size)
        }
        fn bake(&mut self, _entry: &BakedLocalShadow, _indices: &mut Vec<usize>) -> Result<()> {
            Ok(())
        }
    }

    let (mut device, mut context) = (None, None);
    // SAFETY: The requested feature-level slice and both output slots live through device creation.
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_WARP,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_FLAG(0),
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )?;
    }
    let device = device.unwrap();
    let bank = OmniShadowBank::new(create_black_cube_array_srv(&device)?.0);
    let mut lights = Vec::with_capacity(MAX_OMNI_SHADOWS + 1);
    for _ in 0..(MAX_OMNI_SHADOWS - 1) {
        lights.push(fade_test_light(Vec3::new(5.0, 0.0, 0.0), 30.0));
    }
    lights.push(fade_test_light(Vec3::ZERO, 1.0));
    lights.push(fade_test_light(Vec3::new(10.0, 0.0, 0.0), 1.0));
    let env = ZoneEnvironment::default().evaluate(12.0);
    Ok((bank, lights, env, NoopWriter { device }))
}

#[test]
fn graphics_evicted_local_shadow_fades_out_before_slot_reassignment() -> Result<()> {
    let (mut bank, lights, env, mut writer) = fade_test_bank_and_lights()?;
    let changes = ShadowChanges::default();

    // Cold-start at x = 4.9 so lights 0..=19 occupy all 20 slots at fade 0.0.
    bank.update(
        ShadowScene {
            lights: &lights,
            changes: &changes,
            env: &env,
            camera: Vec3::new(4.9, 0.0, 0.0),
            show_furniture: true,
            hour: 12.0,
            dt: 1.0 / 60.0,
            synthetic: true,
        },
        &mut writer,
    )?;
    assert_eq!(bank.get_for_light(19).unwrap().fade, 0.0);
    assert!(bank.get_for_light(20).is_none());

    // Step across bisector (step < 2.5m): light 19 must fade out from 0.0 -> 1.0 BEFORE 20 takes the slot.
    let mut prev_fade = 0.0f32;
    for step in 1..=3 {
        bank.update(
            ShadowScene {
                lights: &lights,
                changes: &changes,
                env: &env,
                camera: Vec3::new(5.4, 0.0, 0.0),
                show_furniture: true,
                hour: 12.0,
                dt: 0.1,
                synthetic: false,
            },
            &mut writer,
        )?;
        let e19 = bank
            .get_for_light(19)
            .expect("evicted light must remain published while fading out");
        assert!(
            e19.fade > prev_fade && e19.fade < 1.0,
            "step {step}: expected fade in (prev={prev_fade}, 1.0), got {}",
            e19.fade
        );
        prev_fade = e19.fade;
        assert!(
            bank.get_for_light(20).is_none(),
            "step {step}: newcomer 20 must wait until 19 finishes fading out"
        );
    }

    // Complete light 19 fade-out to >= 1.0 on frame 4.
    bank.update(
        ShadowScene {
            lights: &lights,
            changes: &changes,
            env: &env,
            camera: Vec3::new(5.4, 0.0, 0.0),
            show_furniture: true,
            hour: 12.0,
            dt: 0.11,
            synthetic: false,
        },
        &mut writer,
    )?;
    assert!(bank.get_for_light(19).is_none());

    // While stationary on frame 5, deferred newcomer 20 claims the freed slot starting at fade = 1.0.
    bank.update(
        ShadowScene {
            lights: &lights,
            changes: &changes,
            env: &env,
            camera: Vec3::new(5.4, 0.0, 0.0),
            show_furniture: true,
            hour: 12.0,
            dt: 0.1,
            synthetic: false,
        },
        &mut writer,
    )?;
    let e20_start = bank
        .get_for_light(20)
        .expect("deferred newcomer must claim the freed slot");
    assert_eq!(e20_start.fade, 1.0);

    let mut prev_in = e20_start.fade;
    for _ in 0..4 {
        bank.update(
            ShadowScene {
                lights: &lights,
                changes: &changes,
                env: &env,
                camera: Vec3::new(5.4, 0.0, 0.0),
                show_furniture: true,
                hour: 12.0,
                dt: 0.11,
                synthetic: false,
            },
            &mut writer,
        )?;
        let f = bank.get_for_light(20).unwrap().fade;
        assert!(f <= prev_in, "fade-in must decrease monotonically");
        prev_in = f;
    }
    assert_eq!(bank.get_for_light(20).unwrap().fade, 0.0);

    // Once settled, stationary frames must submit zero bakes.
    bank.update(
        ShadowScene {
            lights: &lights,
            changes: &changes,
            env: &env,
            camera: Vec3::new(5.4, 0.0, 0.0),
            show_furniture: true,
            hour: 12.0,
            dt: 1.0 / 60.0,
            synthetic: false,
        },
        &mut writer,
    )?;
    assert_eq!(bank.last_bake_count, 0);
    Ok(())
}

#[test]
fn graphics_fading_local_shadow_reclaims_slot_on_camera_reversal() -> Result<()> {
    let (mut bank, lights, env, mut writer) = fade_test_bank_and_lights()?;
    let changes = ShadowChanges::default();

    bank.update(
        ShadowScene {
            lights: &lights,
            changes: &changes,
            env: &env,
            camera: Vec3::new(4.9, 0.0, 0.0),
            show_furniture: true,
            hour: 12.0,
            dt: 1.0 / 60.0,
            synthetic: true,
        },
        &mut writer,
    )?;

    // Fade light 19 partway out (fade = 0.5).
    for _ in 0..2 {
        bank.update(
            ShadowScene {
                lights: &lights,
                changes: &changes,
                env: &env,
                camera: Vec3::new(5.4, 0.0, 0.0),
                show_furniture: true,
                hour: 12.0,
                dt: 0.1,
                synthetic: false,
            },
            &mut writer,
        )?;
    }
    assert!((bank.get_for_light(19).unwrap().fade - 0.5).abs() < 1e-5);

    // Reverse camera back before fade completes: 19 stays published and smoothly fades back to 0.0.
    bank.update(
        ShadowScene {
            lights: &lights,
            changes: &changes,
            env: &env,
            camera: Vec3::new(4.4, 0.0, 0.0),
            show_furniture: true,
            hour: 12.0,
            dt: 0.1,
            synthetic: false,
        },
        &mut writer,
    )?;
    let mid = bank
        .get_for_light(19)
        .expect("light 19 must never unpublish during camera reversal");
    assert!((mid.fade - 0.25).abs() < 1e-5);

    bank.update(
        ShadowScene {
            lights: &lights,
            changes: &changes,
            env: &env,
            camera: Vec3::new(4.4, 0.0, 0.0),
            show_furniture: true,
            hour: 12.0,
            dt: 0.11,
            synthetic: false,
        },
        &mut writer,
    )?;
    assert_eq!(bank.get_for_light(19).unwrap().fade, 0.0);
    assert!(bank.get_for_light(20).is_none());
    Ok(())
}
