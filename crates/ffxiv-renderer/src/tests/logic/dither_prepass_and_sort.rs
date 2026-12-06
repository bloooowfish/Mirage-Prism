use crate::renderer::batches::compile::classify_discard_mode;
use crate::renderer::batches::instance_pack::instance_dither_alpha_from_d2;
use crate::renderer::culling::light_volume::DepthSideMode;
use crate::renderer::lighting_passes::{PreparedLocalLight, VolMeshKind, local_light_sort_key};
use crate::renderer::params::ScissorRect;
use crate::renderer::types::DiscardMode;
use crate::scene::{LightFalloffType, OwnerTag, SceneLight, SceneLightShape};
use glam::{Mat4, Vec3};

#[test]
fn classify_discard_mode_allows_dither_only_when_non_dither_has_zero_discards() {
    assert_eq!(
        classify_discard_mode(Some(0), false, None),
        DiscardMode::None
    );
    assert_eq!(
        classify_discard_mode(Some(0), true, Some(Some(0))),
        DiscardMode::None
    );
    assert_eq!(
        classify_discard_mode(Some(1), true, Some(Some(0))),
        DiscardMode::DitherOnly
    );
    // Any second discard (e.g. alpha-test / dissolve) must stay on Always.
    assert_eq!(
        classify_discard_mode(Some(2), true, Some(Some(0))),
        DiscardMode::Always
    );
    assert_eq!(
        classify_discard_mode(Some(1), false, Some(Some(0))),
        DiscardMode::Always
    );
    assert_eq!(
        classify_discard_mode(Some(1), true, Some(Some(1))),
        DiscardMode::Always
    );
    assert_eq!(
        classify_discard_mode(Some(1), true, None),
        DiscardMode::Always
    );
    assert_eq!(
        classify_discard_mode(Some(1), true, Some(None)),
        DiscardMode::Always
    );
    assert_eq!(
        classify_discard_mode(None, true, Some(Some(0))),
        DiscardMode::Always
    );
}

#[test]
fn dither_alpha_boundary_routes_only_full_opaque_instances_to_prepass() {
    assert_eq!(instance_dither_alpha_from_d2(10000.0, 0.5), 1.0);
    // clip = 20.0 -> fade_band = 3.0 -> threshold dist = 17.0 (d2 = 289.0)
    assert_eq!(instance_dither_alpha_from_d2(17.0 * 17.0, 20.0), 1.0);
    assert_eq!(instance_dither_alpha_from_d2(10.0 * 10.0, 20.0), 1.0);
    let fading = instance_dither_alpha_from_d2(18.0 * 18.0, 20.0);
    assert!(fading < 1.0 && fading > 0.0);
}

#[test]
fn local_light_sort_key_groups_gobos_and_breaks_ties_deterministically() {
    let make_light = |tex: Option<&str>| SceneLight {
        shape: SceneLightShape::Spot,
        position: Vec3::ZERO,
        direction: Vec3::NEG_Y,
        world: Mat4::IDENTITY,
        root_world: Mat4::IDENTITY,
        world_scale: 1.0,
        base_color_linear: [1.0; 3],
        color_linear: [1.0; 3],
        intensity: 1.0,
        falloff_type: LightFalloffType::Linear,
        range_rate: 1.0,
        effective_range: 10.0,
        attenuation_scale: 1.0,
        spot_angle_deg: 90.0,
        spot_cone_falloff_deg: 20.0,
        flat_skew_rad: [0.0; 2],
        specular_enabled: true,
        bg_shadow_enabled: true,
        char_shadow_enabled: true,
        from_furniture: false,
        owner: OwnerTag::WORLD,
        owner_furniture_id: None,
        is_chandelier: false,
        base_visible: true,
        base_light_active: true,
        visible: true,
        editor_hidden: false,
        anim_seed: 0,
        anim_chain: Vec::new(),
        texture_path: tex.map(str::to_owned),
        follows_directional_light: false,
        ssao_omnishadows: true,
        shadow_plane_near: 0.05,
        clip_bounds: Default::default(),
        plane_extents: [4.0, 1.0],
    };
    let make_item = |light_idx: usize| PreparedLocalLight {
        light_idx,
        l_scale: 1.0,
        vol_mesh: VolMeshKind::Cone,
        depth_mode: DepthSideMode::Back,
        vol_world: Mat4::IDENTITY,
        scissor: ScissorRect {
            left: 0,
            top: 0,
            right: 1,
            bottom: 1,
        },
    };
    let lights = [
        make_light(Some("bgcommon/gobo_b.tex")),
        make_light(Some("bgcommon/gobo_a.tex")),
        make_light(None),
        make_light(Some("bgcommon/gobo_b.tex")),
    ];
    let mut rows: Vec<PreparedLocalLight> = (0..lights.len()).map(make_item).collect();
    let mut reversed = rows.clone();
    reversed.reverse();

    let key = |item: &PreparedLocalLight| {
        let light = &lights[item.light_idx];
        local_light_sort_key(item, light, true, light.texture_path.is_some())
    };
    rows.sort_unstable_by(|a, b| key(a).cmp(&key(b)));
    reversed.sort_unstable_by(|a, b| key(a).cmp(&key(b)));

    let ids: Vec<usize> = rows.iter().map(|i| i.light_idx).collect();
    let rev_ids: Vec<usize> = reversed.iter().map(|i| i.light_idx).collect();
    assert_eq!(ids, rev_ids);
    assert_eq!(ids, vec![2, 1, 0, 3]);
}
