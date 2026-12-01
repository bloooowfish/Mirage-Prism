use super::*;
use crate::assets::env::ZoneEnvironment;
use crate::renderer::d3d_helpers::create_black_cube_array_srv;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_FLAG, D3D11_SDK_VERSION, D3D11CreateDevice,
};

struct FaultWriter {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    fail_allocation: bool,
    fail_after_clear: bool,
}

impl FaultWriter {
    fn new() -> Result<Self> {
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
        Ok(Self {
            device: device.unwrap(),
            context: context.unwrap(),
            fail_allocation: false,
            fail_after_clear: false,
        })
    }
}

impl ShadowWriter for FaultWriter {
    fn create_target(&self, size: u32) -> Result<ShadowTexture> {
        anyhow::ensure!(!self.fail_allocation, "injected target allocation failure");
        create_depth_target(&self.device, size)
    }

    fn bake(&mut self, entry: &BakedLocalShadow, _indices: &mut Vec<usize>) -> Result<()> {
        // SAFETY: This is a writable depth view created by the writer's own device.
        unsafe {
            self.context
                .ClearDepthStencilView(&entry.dsv, D3D11_CLEAR_DEPTH.0, 1.0, 0);
        }
        anyhow::ensure!(
            !self.fail_after_clear,
            "injected failure after the first depth write"
        );
        Ok(())
    }
}

fn light(index: usize) -> SceneLight {
    let position = Vec3::new(index as f32, 0.0, 0.0);
    SceneLight {
        shape: SceneLightShape::Flat,
        position,
        direction: Vec3::Z,
        world: Mat4::from_translation(position),
        root_world: Mat4::from_translation(position),
        world_scale: 1.0,
        base_color_linear: [1.0; 3],
        color_linear: [1.0; 3],
        intensity: 1.0,
        falloff_type: crate::scene::LightFalloffType::Linear,
        range_rate: 1.0,
        effective_range: 5.0,
        attenuation_scale: 1.0,
        spot_angle_deg: 60.0,
        spot_cone_falloff_deg: 20.0,
        flat_skew_rad: [0.0; 2],
        specular_enabled: true,
        bg_shadow_enabled: true,
        char_shadow_enabled: true,
        from_furniture: false,
        owner_furniture_id: Some(index as u32),
        owner: crate::scene::OwnerTag::WORLD,
        is_chandelier: false,
        base_visible: true,
        base_light_active: true,
        editor_hidden: false,
        visible: true,
        anim_seed: 0,
        anim_chain: vec![],
        texture_path: None,
        follows_directional_light: false,
        ssao_omnishadows: true,
        shadow_plane_near: 0.05,
        clip_bounds: Default::default(),
        plane_extents: [1.0, 1.0],
    }
}

fn frame<'a>(
    lights: &'a [SceneLight],
    changes: &'a ShadowChanges,
    env: &'a EvaluatedEnv,
) -> ShadowScene<'a> {
    ShadowScene {
        lights,
        changes,
        env,
        camera: Vec3::ZERO,
        show_furniture: true,
        hour: 12.0,
        dt: 1.0 / 60.0,
        synthetic: false,
    }
}

#[test]
fn graphics_shadow_replacement_failure_preserves_complete_maps_and_retries() -> Result<()> {
    let mut writer = FaultWriter::new()?;
    let mut bank = OmniShadowBank::new(create_black_cube_array_srv(&writer.device)?.0);
    let env = ZoneEnvironment::default().evaluate(12.0);
    let mut lights: Vec<_> = (0..=MAX_OMNI_SHADOWS).map(light).collect();
    let new = MAX_OMNI_SHADOWS;
    lights[new].visible = false;
    lights[new].shape = SceneLightShape::Spot;
    let mut changes = ShadowChanges::default();
    bank.update(frame(&lights, &changes, &env), &mut writer)?;
    let old_view = bank.get_for_light(0).unwrap().dsv.clone();
    lights[0].visible = false;
    lights[new].visible = true;
    changes.lights.extend([0, new]);

    writer.fail_allocation = true;
    assert!(
        bank.update(frame(&lights, &changes, &env), &mut writer)
            .is_err()
    );
    assert_eq!(bank.get_for_light(0).unwrap().dsv, old_view);
    assert!(bank.get_for_light(new).is_none());
    assert!(bank.refresh.next().is_some());

    writer.fail_allocation = false;
    writer.fail_after_clear = true;
    assert!(
        bank.update(frame(&lights, &changes, &env), &mut writer)
            .is_err()
    );
    assert_eq!(bank.get_for_light(0).unwrap().dsv, old_view);
    assert!(bank.get_for_light(new).is_none());

    writer.fail_after_clear = false;
    bank.update(frame(&lights, &changes, &env), &mut writer)?;
    assert!(bank.get_for_light(0).is_none());
    assert_eq!(bank.get_for_light(new).unwrap().kind, BakedShadowKind::Spot);

    // The next update writes directly into the current spot map. Its clear invalidates the old depth.
    changes.lights = vec![new];
    writer.fail_after_clear = true;
    assert!(
        bank.update(frame(&lights, &changes, &env), &mut writer)
            .is_err()
    );
    assert!(bank.get_for_light(new).is_none());
    assert!(bank.refresh.next().is_some());
    writer.fail_after_clear = false;
    bank.update(frame(&lights, &changes, &env), &mut writer)?;
    assert_eq!(
        bank.get_for_light(new).unwrap().owner_furniture_id,
        Some(new as u32)
    );
    assert!(bank.refresh.next().is_none());
    Ok(())
}

#[test]
fn flat_shadow_far_corner_invalidates_the_cached_map() {
    let mut l = light(0);
    l.shape = SceneLightShape::Flat;
    l.plane_extents = [2.0, 2.0];
    l.clip_bounds.max.z = 4.0;
    let corner = l.position + Vec3::new(1.0, 1.0, 3.9);
    let mut changes = ShadowChanges::default();
    changes.caster(None, None, Some((corner, corner)));
    assert!(changes.affects(0, &l));

    l.shadow_plane_near = 70.0;
    assert_eq!(compute_shadow_near_far(&l), (70.0, 70.1));
}
