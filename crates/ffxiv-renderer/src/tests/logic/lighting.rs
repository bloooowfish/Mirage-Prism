#[test]
fn fixed_and_unbound_directional_shafts_use_distinct_lighting() {
    use crate::assets::env::ZoneEnvironment;
    use crate::renderer::lightshaft::shaft_lighting;
    use glam::Vec3;

    let mut env = ZoneEnvironment::default().evaluate_at(0.0, Vec3::ZERO);
    env.is_day = false;
    assert_eq!(shaft_lighting(false, None, &env), Some((Vec3::Z, [1.0; 3])));
    assert_eq!(shaft_lighting(true, None, &env), None);
    env.is_day = true;
    env.sun_dir = Vec3::X;
    env.celestial_light_ray = Vec3::NEG_X;
    let (ray, _) = shaft_lighting(true, None, &env).unwrap();
    assert_eq!(ray, Vec3::NEG_X);
    assert_eq!(shaft_lighting(false, None, &env), Some((Vec3::Z, [1.0; 3])));
}

#[test]
fn bg_shadow_raster_is_independent_of_color_raster() {
    use crate::assets::mdl::MeshCategory;
    use crate::renderer::omni_shadow::local_shadow_two_sided;

    assert!(local_shadow_two_sided(
        MeshCategory::MaterialChange,
        false,
        0
    ));
    assert!(!local_shadow_two_sided(
        MeshCategory::MaterialChange,
        false,
        1
    ));
    assert!(local_shadow_two_sided(MeshCategory::Main, false, 0));
    assert!(!local_shadow_two_sided(MeshCategory::Main, false, 2));
    assert!(local_shadow_two_sided(MeshCategory::Main, true, 0));
}

#[test]
fn omni_shadow_index_lut_matches_shader_dot() {
    use crate::renderer::omni_shadow::{
        TETRA_FACES, TETRA_HALF_FOV_TAN, d3d11_cubemap_face_dir, perspective_rh_d3d11,
        shadow_look_at_rh_dir, tetrahedral_face_for_dir,
    };
    use glam::{Vec3, Vec4};

    let fov = 2.0 * TETRA_HALF_FOV_TAN.atan();
    let proj = perspective_rh_d3d11(fov, 1.0, 0.30, 16.0);

    for face in 0..6usize {
        for iy in 0..8usize {
            let v = ((iy as f32 + 0.5) / 8.0) * 2.0 - 1.0;
            for ix in 0..8usize {
                let u = ((ix as f32 + 0.5) / 8.0) * 2.0 - 1.0;
                let dir = d3d11_cubemap_face_dir(face, u, v);
                let k = tetrahedral_face_for_dir(dir);
                let rgba = match k {
                    0 => [0.0f32, 0.0, 0.0, 0.0],
                    1 => [0.0, 1.0, 0.0, 0.0],
                    2 => [0.0, 0.0, 1.0, 0.0],
                    _ => [0.0, 0.0, 0.0, 1.0],
                };
                let decoded = (rgba[1] * 1.0 + rgba[2] * 2.0 + rgba[3] * 3.0).round() as usize;
                assert_eq!(decoded, k);

                let view = shadow_look_at_rh_dir(Vec3::ZERO, TETRA_FACES[k], Vec3::Y);
                let clip = proj * view * Vec4::from((dir * 3.0, 1.0));
                assert!(
                    clip.w > 0.0,
                    "face {k} dir {dir:?} behind camera: w={}",
                    clip.w
                );
                let ndc_x = clip.x / clip.w;
                let ndc_y = clip.y / clip.w;
                assert!(
                    ndc_x.abs() <= 1.001 && ndc_y.abs() <= 1.001,
                    "dir {dir:?} -> face {k} outside tile NDC: ({ndc_x}, {ndc_y})"
                );
            }
        }
    }
}

#[test]
fn frustum_culling_reverse_z_and_forward_z() {
    use crate::renderer::camera::Camera;
    use crate::renderer::culling::Frustum;
    use crate::renderer::omni_shadow::{perspective_rh_d3d11, shadow_look_at_rh_dir};
    use glam::Vec3;

    let cam = Camera::look_at(Vec3::ZERO, Vec3::new(0.0, 0.0, -5.0));
    let view = cam.view_matrix();
    let rev_proj = cam.projection_matrix(16.0 / 9.0);
    let rev_f = Frustum::from_view_proj(rev_proj * view);

    // Forward inside frustum
    assert!(rev_f.intersects_aabb(Vec3::new(-0.5, -0.5, -10.5), Vec3::new(0.5, 0.5, -9.5)));
    assert!(rev_f.intersects_sphere(Vec3::new(0.0, 0.0, -10.0), 1.0));
    // Behind camera
    assert!(!rev_f.intersects_aabb(Vec3::new(-1.0, -1.0, 2.0), Vec3::new(1.0, 1.0, 4.0)));
    assert!(!rev_f.intersects_sphere(Vec3::new(0.0, 0.0, 3.0), 1.0));
    // Beyond far (500m)
    assert!(!rev_f.intersects_aabb(Vec3::new(-1.0, -1.0, -520.0), Vec3::new(1.0, 1.0, -510.0)));
    // Far left/right outside
    assert!(!rev_f.intersects_aabb(Vec3::new(20.0, -1.0, -6.0), Vec3::new(22.0, 1.0, -4.0)));
    // Boundary-straddling
    assert!(rev_f.intersects_aabb(Vec3::new(3.0, -1.0, -6.0), Vec3::new(8.0, 1.0, -4.0)));

    // Forward-Z D3D11 perspective
    let fwd_view = shadow_look_at_rh_dir(Vec3::ZERO, Vec3::NEG_Z, Vec3::Y);
    let fwd_proj = perspective_rh_d3d11(60.0f32.to_radians(), 1.0, 0.25, 20.0);
    let fwd_f = Frustum::from_view_proj(fwd_proj * fwd_view);
    assert!(fwd_f.intersects_aabb(Vec3::new(-0.5, -0.5, -10.0), Vec3::new(0.5, 0.5, -9.0)));
    assert!(!fwd_f.intersects_aabb(Vec3::new(-0.5, -0.5, -25.0), Vec3::new(0.5, 0.5, -22.0)));
    assert!(!fwd_f.intersects_aabb(Vec3::new(-0.5, -0.5, 1.0), Vec3::new(0.5, 0.5, 2.0)));
}

#[test]
fn deferred_lighting_reconstructs_the_sampled_depth_texel_center() {
    use crate::renderer::camera::{Camera, pack_common_parameter_scaled};
    use glam::{Vec3, Vec4};

    let camera = Camera::look_at(
        Vec3::new(2.8, 1.409, 5.494),
        Vec3::new(11.303, 3.095, 0.508),
    );
    for (w, h, x, y) in [(1920.0, 1080.0, 1039.5, 395.5), (257.0, 143.0, 0.5, 142.5)] {
        let common = pack_common_parameter_scaled(w, h, 0.9999, 1.0, [0.3, 0.05]);
        let bytes = &common[16..32];
        let row: [f32; 4] = std::array::from_fn(|i| {
            f32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap())
        });
        let vp = camera.projection_matrix(w / h) * camera.view_matrix();
        let actual = vp.inverse().project_point3(Vec3::new(
            x * row[0] + row[2],
            y * row[1] + row[3],
            0.007558,
        ));
        let clip = vp * Vec4::from((actual, 1.0));
        let sample_x = (clip.x / clip.w + 1.0) * 0.5 * w;
        let sample_y = (1.0 - clip.y / clip.w) * 0.5 * h;
        assert!((sample_x - x).abs() < 0.001 && (sample_y - y).abs() < 0.001);
    }
}

#[test]
fn spot_volume_uses_outward_winding_and_conservative_depth_sides() {
    use crate::renderer::culling::light_volume::{CONE_SEGMENTS, DepthSideMode, SpotVolume};
    use glam::Vec3;

    let (vertices, indices) = crate::renderer::build_unit_cone_mesh();
    let origin = Vec3::new(3.0, -2.0, 0.25);
    for axis in [
        Vec3::Y,
        Vec3::NEG_Y,
        Vec3::Z,
        Vec3::new(1.0, -2.0, 0.5).normalize(),
    ] {
        let cone = SpotVolume::new(origin, axis, 24.0, 68.0, 22.0).unwrap();
        let world = cone.world;
        let center = world.transform_point3(Vec3::Z * 0.75);
        let (min, max, sphere, radius) = cone.bounds();
        let points: Vec<_> = vertices
            .iter()
            .map(|v| world.transform_point3((*v).into()))
            .collect();
        for &p in &points {
            assert!(p.cmpge(min).all() && p.cmple(max).all());
            assert!(p.distance(sphere) <= radius + 1e-4);
        }
        assert!(world.determinant() > 0.0);
        for tri in indices.chunks_exact(3) {
            let [a, b, c] = [
                points[tri[0] as usize],
                points[tri[1] as usize],
                points[tri[2] as usize],
            ];
            assert!((b - a).cross(c - a).dot(a - center) > 0.0);
        }
        assert_eq!(
            cone.depth_side(origin - axis, 0.45, 500.0),
            DepthSideMode::Front
        );
        assert_eq!(cone.depth_side(center, 0.45, 500.0), DepthSideMode::Back);
        assert_eq!(cone.depth_side(origin, 0.45, 500.0), DepthSideMode::Quad);
        assert_eq!(cone.depth_side(center, 0.45, 42.0), DepthSideMode::Quad);
        let angle = std::f32::consts::PI / CONE_SEGMENTS as f32;
        let circumradius = 0.85;
        let near_facet = circumradius * (1.0 + angle.cos()) * 0.5;
        let margin_camera = world.transform_point3(Vec3::new(
            near_facet * angle.cos(),
            near_facet * angle.sin(),
            circumradius,
        ));
        assert_eq!(
            cone.depth_side(margin_camera, 0.0, 500.0),
            DepthSideMode::Quad
        );
    }
    assert!(SpotVolume::new(origin, Vec3::Y, 2.0, 100.0, 43.99).is_some());
    assert!(SpotVolume::new(origin, Vec3::Y, 2.0, 100.0, 44.0).is_none());
}

#[test]
fn light_volume_meshes_have_outward_ccw_winding() {
    use glam::Vec3;

    let (sv, si) = crate::renderer::build_unit_sphere_mesh();
    assert!(!sv.is_empty() && si.len() % 3 == 0);
    for tri in si.chunks_exact(3) {
        let p0 = Vec3::from(sv[usize::from(tri[0])]);
        let p1 = Vec3::from(sv[usize::from(tri[1])]);
        let p2 = Vec3::from(sv[usize::from(tri[2])]);
        let n = (p1 - p0).cross(p2 - p0);
        let centroid = (p0 + p1 + p2) / 3.0;
        assert!(
            n.dot(centroid) > 0.0,
            "sphere triangle {tri:?} has inward normal {n:?} at {centroid:?}"
        );
    }

    let (cv, ci) = crate::renderer::build_unit_cone_mesh();
    assert!(!cv.is_empty() && ci.len() % 3 == 0);
    let cone_center = Vec3::new(0.0, 0.0, 0.75);
    for tri in ci.chunks_exact(3) {
        let p0 = Vec3::from(cv[usize::from(tri[0])]);
        let p1 = Vec3::from(cv[usize::from(tri[1])]);
        let p2 = Vec3::from(cv[usize::from(tri[2])]);
        let n = (p1 - p0).cross(p2 - p0);
        let centroid = (p0 + p1 + p2) / 3.0;
        assert!(
            n.dot(centroid - cone_center) > 0.0,
            "cone triangle {tri:?} has inward normal {n:?} at {centroid:?}"
        );
    }
}

#[test]
fn r9_plane_light_skew_and_fade_params() {
    use crate::assets::env::ZoneEnvironment;
    use crate::renderer::{compute_plane_skew, pack_local_light_param};
    use crate::scene::{LightFalloffType, SceneLight, SceneLightShape};
    use glam::{Mat4, Vec3};

    let light = SceneLight {
        shape: SceneLightShape::Flat,
        position: Vec3::new(0.0, 2.0, -4.0),
        direction: Vec3::Z,
        world: Mat4::from_translation(Vec3::new(0.0, 2.0, -4.0)),
        root_world: Mat4::from_translation(Vec3::new(0.0, 2.0, -4.0)),
        world_scale: 1.0,
        base_color_linear: [100.0, 100.0, 100.0],
        color_linear: [100.0, 100.0, 100.0],
        intensity: 10.0,
        falloff_type: LightFalloffType::Cubic,
        range_rate: 2.0,
        effective_range: 13.66,
        attenuation_scale: 0.5,
        spot_angle_deg: 0.0,
        spot_cone_falloff_deg: 25.0,
        flat_skew_rad: [0.0, 0.0],
        specular_enabled: true,
        bg_shadow_enabled: true,
        char_shadow_enabled: true,
        from_furniture: false,
        owner: crate::scene::OwnerTag::WORLD,
        owner_furniture_id: None,
        is_chandelier: false,
        base_visible: true,
        base_light_active: true,
        visible: true,
        editor_hidden: false,
        anim_seed: 0,
        anim_chain: Vec::new(),
        texture_path: None,
        follows_directional_light: true,
        ssao_omnishadows: false,
        clip_bounds: crate::assets::light_clip::LightClipBounds {
            min: Vec3::new(-8.0, -3.0, -8.0),
            max: Vec3::new(8.0, 1.0, 8.0),
        },
        plane_extents: [0.7, 1.0],
        shadow_plane_near: 0.5,
    };

    let mut eval_env = ZoneEnvironment::default().evaluate(12.0);
    eval_env.sun_dir = Vec3::new(0.0, 0.5, -1.0).normalize();
    eval_env.dir_light_color_sq = [0.25, 0.25, 0.25];
    eval_env.local_specular_gain_sq = 1.0;

    let (ray_local, _wd, incidence_cos, _m_world_skew) = compute_plane_skew(&light, &eval_env);
    assert!(incidence_cos > 0.8 && ray_local.z > 0.8);

    let bytes = pack_local_light_param(
        &light,
        &eval_env,
        Mat4::IDENTITY,
        Mat4::IDENTITY,
        Mat4::IDENTITY,
        1.0,
        1.0,
    );
    let rows: &[[f32; 4]] = bytemuck::cast_slice(&bytes);
    let f = 25.0 / 50.0;
    let diag = 0.7f32.hypot(1.0);
    assert!((rows[7][0] - diag / f).abs() < 1e-4);
    assert!((rows[7][1] - diag / f).abs() < 1e-4);
    assert!((rows[8][0] - 1.0 / (0.7 + 2.0 * f)).abs() < 1e-4);
    assert!((rows[8][1] - 1.0 / (1.0 + 2.0 * f)).abs() < 1e-4);
    assert!((rows[5][2] - 8.0).abs() < 1e-4);
    assert!((rows[5][3] - 8.0 / 13.66).abs() < 1e-4);
    // Must not double-multiply by light.intensity; applies dir_light * incidence_cos cleanly
    let expected_diff = 100.0 * 0.25 * incidence_cos;
    assert!((rows[2][0] - expected_diff).abs() < 1e-3);

    // Opposite-facing window receives zero incidence
    eval_env.sun_dir = Vec3::new(0.0, 0.5, 1.0).normalize();
    let (_, _, opp_cos, _) = compute_plane_skew(&light, &eval_env);
    assert_eq!(opp_cos, 0.0);
}

#[test]
fn r10_omni_shadow_20_slots_fov140_bias() {
    use crate::assets::env::ZoneEnvironment;
    use crate::renderer::{
        LocalLightPackCamera, MAX_OMNI_SHADOWS, RETAIL_SHADOW_BIAS_PARAM, TETRA_HALF_FOV_TAN,
        compute_shadow_near_far, pack_local_light_param_with_slot, rank_shadow_candidates,
        step_shadow_fade,
    };
    use crate::scene::{SceneLight, SceneLightShape};
    use glam::{Mat4, Vec3};

    assert_eq!(MAX_OMNI_SHADOWS, 20);
    assert!((TETRA_HALF_FOV_TAN - 70.0_f32.to_radians().tan()).abs() < 1e-5);
    assert_eq!(RETAIL_SHADOW_BIAS_PARAM, [0.0, 0.05, 1.0, 0.0]);

    let make_light = |pos: Vec3, bg_shadow_enabled: bool, shape: SceneLightShape| SceneLight {
        shape,
        position: pos,
        direction: Vec3::NEG_Y,
        world: Mat4::from_translation(pos),
        root_world: Mat4::from_translation(pos),
        world_scale: 1.0,
        base_color_linear: [1.0, 1.0, 1.0],
        color_linear: [1.0, 1.0, 1.0],
        intensity: 1.0,
        falloff_type: crate::scene::LightFalloffType::Linear,
        range_rate: 1.0,
        effective_range: 10.0,
        attenuation_scale: 1.0,
        spot_angle_deg: 90.0,
        spot_cone_falloff_deg: 20.0,
        flat_skew_rad: [0.0; 2],
        specular_enabled: true,
        bg_shadow_enabled,
        char_shadow_enabled: true,
        from_furniture: false,
        owner: crate::scene::OwnerTag::WORLD,
        owner_furniture_id: None,
        is_chandelier: false,
        base_visible: true,
        base_light_active: true,
        visible: true,
        editor_hidden: false,
        anim_seed: 0,
        anim_chain: Vec::new(),
        texture_path: None,
        follows_directional_light: false,
        ssao_omnishadows: true,
        shadow_plane_near: 0.05,
        clip_bounds: Default::default(),
        plane_extents: [4.0, 1.0],
    };

    let (near, far) = compute_shadow_near_far(&make_light(Vec3::ZERO, true, SceneLightShape::Line));
    assert!(
        (near - 0.1).abs() < 1e-6,
        "min ShadowPlaneNear clamp is 0.1"
    );
    assert!(
        (far - 12.0).abs() < 1e-4,
        "Line adds 0.5*sx to ShadowPlaneFar"
    );

    let mut lights: Vec<SceneLight> = (0..25)
        .map(|i| {
            make_light(
                Vec3::new(((i + 1) as f32) * 2.0, 0.0, 0.0),
                i != 1, // light 1 ForceOff
                SceneLightShape::Point,
            )
        })
        .collect();
    // Reverse one far light to be closest
    lights[24].position = Vec3::new(0.25, 0.0, 0.0);

    let ranked = rank_shadow_candidates(&lights, Vec3::ZERO);
    assert_eq!(ranked.len(), 20);
    assert_eq!(ranked[0], 24, "closest shadowed light sorted first");
    assert!(!ranked.contains(&1), "ForceOff light excluded");

    let mut fade = 0.0;
    fade = step_shadow_fade(fade, false, 0.2);
    assert!((fade - 0.5).abs() < 1e-5);
    fade = step_shadow_fade(fade, false, 0.2);
    assert!((fade - 1.0).abs() < 1e-5);
    fade = step_shadow_fade(fade, true, 0.1);
    assert!((fade - 0.75).abs() < 1e-5);

    let eval_env = ZoneEnvironment::default().evaluate(12.0);
    let cb = pack_local_light_param_with_slot(
        &lights[0],
        &eval_env,
        &LocalLightPackCamera {
            view: Mat4::IDENTITY,
            inv_cam_view: Mat4::IDENTITY,
            vol_wvp: Mat4::IDENTITY,
        },
        1.0,
        0.0,
        Some(2),
    );
    let rows: [[f32; 4]; 25] = bytemuck::pod_read_unaligned(&cb);
    assert_eq!(rows[8], [0.0, 0.0, 1.0, 0.0]);
}

#[test]
fn r10_linelight_capsule_cb() {
    use crate::assets::env::ZoneEnvironment;
    use crate::renderer::{
        LocalLightPackCamera, build_unit_box_mesh, pack_local_light_param_with_slot,
    };
    use crate::scene::{SceneLight, SceneLightShape};
    use glam::{Mat4, Vec3};

    let (verts, idx) = build_unit_box_mesh();
    assert_eq!(verts.len(), 8);
    assert_eq!(idx.len(), 36);
    for v in verts {
        assert!(v[0].abs() == 0.5 && v[1].abs() == 0.5 && v[2].abs() == 0.5);
    }

    let pos = Vec3::new(1.0, 2.0, 3.0);
    let line_light = SceneLight {
        shape: SceneLightShape::Line,
        position: pos,
        direction: Vec3::NEG_Y,
        world: Mat4::from_translation(pos),
        root_world: Mat4::from_translation(pos),
        world_scale: 1.0,
        base_color_linear: [1.0, 0.5, 0.25],
        color_linear: [1.0, 0.5, 0.25],
        intensity: 1.0,
        falloff_type: crate::scene::LightFalloffType::Linear,
        range_rate: 1.0,
        effective_range: 5.0,
        attenuation_scale: 1.0,
        spot_angle_deg: 0.0,
        spot_cone_falloff_deg: 0.0,
        flat_skew_rad: [0.0; 2],
        specular_enabled: false,
        bg_shadow_enabled: true,
        char_shadow_enabled: true,
        from_furniture: false,
        owner: crate::scene::OwnerTag::WORLD,
        owner_furniture_id: None,
        is_chandelier: false,
        base_visible: true,
        base_light_active: true,
        visible: true,
        editor_hidden: false,
        anim_seed: 0,
        anim_chain: Vec::new(),
        texture_path: None,
        follows_directional_light: false,
        ssao_omnishadows: true,
        shadow_plane_near: 0.2,
        clip_bounds: Default::default(),
        plane_extents: [4.0, 1.0],
    };

    let eval_env = ZoneEnvironment::default().evaluate(12.0);
    let cb = pack_local_light_param_with_slot(
        &line_light,
        &eval_env,
        &LocalLightPackCamera {
            view: Mat4::IDENTITY,
            inv_cam_view: Mat4::IDENTITY,
            vol_wvp: Mat4::IDENTITY,
        },
        1.0,
        0.25,
        Some(1),
    );
    let rows: [[f32; 4]; 25] = bytemuck::pod_read_unaligned(&cb);
    assert_eq!(rows[0], [-1.0, 2.0, 3.0, 0.0]);
    assert_eq!(rows[1], [4.0, 0.0, 0.0, 0.0]);
    assert!((rows[4][0] - 1.0 / 16.0).abs() < 1e-6);
    assert_eq!(rows[5], [-10000.0; 4]);
    assert_eq!(rows[6], [10000.0; 4]);
    assert_eq!(rows[8], [0.0, 1.0, 0.0, 0.0]);
    assert!((rows[16][3] + 1.0).abs() < 1e-6 && (rows[17][3] + 2.0).abs() < 1e-6);
    assert!((rows[24][0] - 0.25).abs() < 1e-6);
}

#[test]
fn r14_envb_wind_wetness_lightshaft_and_envspace() {
    use crate::assets::env::{
        LightShaftKey, PrecipitationKey, WindKey, ZoneEnvLocation, ZoneEnvSpace, ZoneEnvironment,
        ZoneWeatherPreset,
    };
    use glam::Vec3;

    let env = ZoneEnvironment {
        is_indoor_housing: false,
        env_map_path: Some("cube_a.tex".to_string()),
        env_locations: vec![
            ZoneEnvLocation {
                instance_id: 100,
                amb_path: "amb_a.amb".to_string(),
                env_map_path: "cube_a.tex".to_string(),
            },
            ZoneEnvLocation {
                instance_id: 200,
                amb_path: "amb_b.amb".to_string(),
                env_map_path: "cube_b.tex".to_string(),
            },
        ],
        env_spaces: vec![
            ZoneEnvSpace {
                envb_path: "a.envb".to_string(),
                index: 0,
                env_location_instance_id: 100,
                priority: 1,
                effective_range: 100.0,
                center: Vec3::ZERO,
                half_extents: Vec3::splat(50.0),
                ..ZoneEnvSpace::default()
            },
            ZoneEnvSpace {
                envb_path: "b.envb".to_string(),
                index: 1,
                env_location_instance_id: 200,
                priority: 10,
                effective_range: 5.0,
                center: Vec3::new(10.0, 0.0, 10.0),
                half_extents: Vec3::new(4.0, 4.0, 4.0),
                ..ZoneEnvSpace::default()
            },
        ],
        active: ZoneWeatherPreset {
            wind_keys: vec![WindKey {
                time_sec: 43200.0,
                azimuth_deg: 90.0,
                min_strength: 0.4,
                max_strength: 0.8,
                wavelength: 12.0,
            }],
            rain_keys: vec![PrecipitationKey {
                time_sec: 43200.0,
                density: 0.4,
                ..PrecipitationKey::default()
            }],
            lightshaft_keys: vec![LightShaftKey {
                time_sec: 43200.0,
                color_rgb: [0.9, 0.8, 0.6],
                radiance_rgb: [1.0, 0.9, 0.7],
                scale: 1.5,
                param: 1.0,
            }],
            ..ZoneWeatherPreset::default()
        },
        ..ZoneEnvironment::default()
    };

    let paths = env.unique_env_map_paths();
    assert_eq!(
        paths,
        vec!["cube_a.tex".to_string(), "cube_b.tex".to_string()]
    );
    assert_eq!(env.select_env_location_slice(Vec3::new(0.0, 0.0, 0.0)), 0);
    assert_eq!(env.select_env_location_slice(Vec3::new(10.0, 1.0, 10.0)), 1);

    let eval = env.evaluate(12.0);
    assert!((eval.wind_dir_world.length() - 1.0).abs() < 1e-4);
    assert!((eval.wind_dir_world.x - 1.0).abs() < 1e-4);
    assert!((eval.wind_strength - 0.6).abs() < 1e-4);
    assert!((eval.wetness_0 - 0.4).abs() < 1e-4);
    assert!((eval.wetness_1 - 0.8).abs() < 1e-4);
    assert!(eval.lightshaft_present);
    assert!((eval.lightshaft_color[0] - 0.9).abs() < 1e-4);
    assert!((eval.lightshaft_scale - 1.5).abs() < 1e-4);

    let indoor = ZoneEnvironment {
        is_indoor_housing: true,
        ..env
    };
    let indoor_eval = indoor.evaluate(12.0);
    assert_eq!(indoor_eval.wetness_0, 0.0);
    assert_eq!(indoor_eval.wetness_1, 1.0);
}

#[test]
fn retail_local_shadow_d16_bias_cutoff_plane_distance_and_dynamic_mask() {
    use crate::renderer::omni_shadow::{
        DEFAULT_MAX_DYNAMIC_LOCAL_SHADOWS, LOCAL_SHADOW_DEPTH_BIAS_NEAR_D16, MAX_OMNI_SHADOWS,
        light_includes_furniture_casters, light_signed_distance, local_shadow_depth_bias_d16,
        meets_retail_shadow_intensity_cutoff, rank_shadow_candidates, select_dynamic_shadow_slots,
    };
    use crate::scene::{LightFalloffType, SceneLight, SceneLightShape};
    use glam::{Mat4, Vec3};

    assert_eq!(LOCAL_SHADOW_DEPTH_BIAS_NEAR_D16, 6);
    assert_eq!(local_shadow_depth_bias_d16(0.0), 6);
    assert_eq!(local_shadow_depth_bias_d16(40.0), 6);
    assert_eq!(local_shadow_depth_bias_d16(f32::NAN), 6);
    assert_eq!(local_shadow_depth_bias_d16(220.0), 68);
    assert_eq!(local_shadow_depth_bias_d16(400.0), 131);
    assert_eq!(local_shadow_depth_bias_d16(800.0), 131);
    assert_eq!(DEFAULT_MAX_DYNAMIC_LOCAL_SHADOWS, 20);

    let make = |pos: Vec3, shape: SceneLightShape, max_lin: f32, char_shadow: bool| SceneLight {
        shape,
        position: pos,
        direction: Vec3::Z,
        world: Mat4::from_translation(pos),
        root_world: Mat4::from_translation(pos),
        world_scale: 1.0,
        base_color_linear: [max_lin; 3],
        color_linear: [max_lin; 3],
        intensity: max_lin.sqrt(),
        falloff_type: LightFalloffType::Linear,
        range_rate: 1.0,
        effective_range: 10.0,
        attenuation_scale: 1.0,
        spot_angle_deg: 60.0,
        spot_cone_falloff_deg: 10.0,
        flat_skew_rad: [0.0; 2],
        specular_enabled: true,
        bg_shadow_enabled: true,
        char_shadow_enabled: char_shadow,
        from_furniture: true,
        owner: crate::scene::OwnerTag::WORLD,
        owner_furniture_id: None,
        is_chandelier: false,
        base_visible: true,
        base_light_active: true,
        visible: true,
        editor_hidden: false,
        anim_seed: 0,
        anim_chain: Vec::new(),
        texture_path: None,
        follows_directional_light: false,
        ssao_omnishadows: true,
        shadow_plane_near: 0.1,
        plane_extents: [4.0, 4.0],
        clip_bounds: Default::default(),
    };

    // Retail intensity cutoff (0x14026b1f0:29): max(RGB)*intensity > 0.3 => max(color_linear) > 0.09.
    let dim = make(Vec3::ZERO, SceneLightShape::Point, 0.29 * 0.29, true);
    let bright = make(
        Vec3::new(2.0, 0.0, 0.0),
        SceneLightShape::Point,
        0.31 * 0.31,
        true,
    );
    assert!(!meets_retail_shadow_intensity_cutoff(&dim));
    assert!(meets_retail_shadow_intensity_cutoff(&bright));
    assert_eq!(rank_shadow_candidates(&[dim, bright], Vec3::ZERO), vec![1]);

    // Retail plane distance (`0x1402C0280`): unsigned >= 0.0 to OBB of extents
    // `(diag + 2*margin, diag + 2*margin, diag + far_z)` shifted `-diag` along local Z.
    let flat = make(Vec3::ZERO, SceneLightShape::Flat, 1.0, true);
    let margin = (flat.spot_cone_falloff_deg / 50.0).max(0.0001);
    let diag = (4.0_f32 + 2.0 * margin).hypot(4.0 + 2.0 * margin);
    let hx = 0.5 * diag + margin;
    assert_eq!(light_signed_distance(&flat, Vec3::new(0.0, 0.0, 5.0)), 0.0);
    assert_eq!(
        light_signed_distance(&flat, Vec3::new(0.0, 0.0, -diag)),
        0.0
    );
    assert!((light_signed_distance(&flat, Vec3::new(5.0, 0.0, 5.0)) - (5.0 - hx)).abs() < 1e-5);

    // Retail SM+128 dynamic shadow mask & sub_14028C4D0:76 furniture caster gating.
    let mut lights = Vec::with_capacity(MAX_OMNI_SHADOWS);
    let mut layout: [Option<(usize, usize)>; MAX_OMNI_SHADOWS] = [None; MAX_OMNI_SHADOWS];
    for (i, slot) in layout.iter_mut().enumerate() {
        // Light 0 has char_shadow=false so it should not consume a dynamic slot.
        lights.push(make(Vec3::ZERO, SceneLightShape::Point, 1.0, i != 0));
        *slot = Some((i, i));
    }
    let mask8 = select_dynamic_shadow_slots(&layout, &lights, 8);
    assert!(!mask8[0]);
    assert!(mask8[1..=8].iter().all(|&b| b));
    assert!(mask8[9..].iter().all(|&b| !b));
    // Static-only BG light (char_shadow=false) still includes furniture even when mask is false.
    assert!(light_includes_furniture_casters(&lights[0], mask8[0]));
    // Dual-flag light (bg_shadow && char_shadow) includes furniture iff active in SM+128.
    assert!(light_includes_furniture_casters(&lights[8], mask8[8]));
    assert!(!light_includes_furniture_casters(&lights[9], mask8[9]));
}

#[test]
fn glare_normalizes_after_combining_both_timelines() {
    use crate::assets::env::normalized_glare;
    assert_eq!(normalized_glare([0.2, 0.6, 0.1, 0.0, 0.0]), [0.2, 0.6]);
    for index in 2..5 {
        let mut inputs = [0.5, 1.0, 0.0, 0.0, 0.0];
        inputs[index] = 2.0;
        assert_eq!(normalized_glare(inputs), [0.25, 0.5]);
    }
}

#[test]
fn lcb_prefab_keys_match_member_depth_and_housing_fallback() {
    use crate::assets::light_clip::{LayoutLightKey, LightClipBounds, LightClipTable};
    use glam::Vec3;
    let root = LayoutLightKey::root(42);
    let first = root.child(4, 1).unwrap();
    let nested = first.child(8, 2).unwrap();
    assert_eq!(nested.members, [4, 8, 0, 0]);
    assert!(first.child(256, 2).is_none());
    assert!(nested.child(1, 5).is_none());
    let early = LightClipBounds {
        min: Vec3::splat(-8.0),
        max: Vec3::splat(8.0),
    };
    let later = LightClipBounds {
        min: Vec3::splat(-4.0),
        max: Vec3::splat(4.0),
    };
    let rows = vec![(first, early), (nested, later)];
    let strict = LightClipTable::resolve_rows(rows.clone(), false);
    let housing = LightClipTable::resolve_rows(rows, true);
    assert_eq!(housing.bounds(Some(nested)), later);
    assert_eq!(housing.bounds(root.child(9, 1)), early);
    assert_eq!(strict.bounds(root.child(9, 1)), LightClipBounds::default());
    assert_eq!(housing.bounds(None), LightClipBounds::default());
    assert_eq!(
        housing.bounds(Some(LayoutLightKey::root(99))),
        LightClipBounds::default()
    );
}

#[test]
fn authored_window_uses_the_padded_diagonal_for_both_shadow_axes() {
    // Retail `Camera_OmniShadow` (`0x1402654C0..0x1402657F5`): `child[0]` uses `width = diag` (`half = 0.5 * diag`).
    let half_extent = crate::renderer::omni_shadow::plane_shadow_half_extent([0.7, 1.0], 15.0);
    assert!((half_extent - 0.5 * 1.3_f32.hypot(1.6)).abs() < 1e-6);
}

#[test]
fn lightshaft_param_uses_retail_scroll_rate_and_downward_ray() {
    use crate::assets::env::ZoneEnvironment;
    use crate::renderer::lightshaft::{
        LIGHTSHAFT_SCROLL_RATE_PER_SEC, pack_lightshaft_param, shaft_lighting,
    };
    use glam::Vec3;

    assert!((LIGHTSHAFT_SCROLL_RATE_PER_SEC - 0.001).abs() < 1e-7);
    let p0 = pack_lightshaft_param(Vec3::new(0.0, -1.0, 0.0), [0.8, 0.7, 0.6], 250.0);
    assert_eq!(p0[0][0..3], [0.0, -1.0, 0.0]);
    assert!((p0[0][3] - 0.25).abs() < 1e-6);
    assert_eq!(p0[1], [0.8, 0.7, 0.6, 0.0]);

    // Wraps cleanly into [0, 1) across 1000s cycle boundaries.
    let p_wrap = pack_lightshaft_param(Vec3::NEG_Y, [1.0; 3], 1250.0);
    assert!((p_wrap[0][3] - 0.25).abs() < 1e-5);
    assert!((0.0..1.0).contains(&p_wrap[0][3]));

    // Upward celestial rays are flipped downward matching retail 0x1402AE977..0x1402AE9A3.
    let mut env = ZoneEnvironment::default().evaluate(12.0);
    env.is_day = true;
    env.celestial_light_ray = Vec3::new(0.3, 0.9, 0.2).normalize();
    let (ray, _) = shaft_lighting(true, None, &env).expect("daytime directional shaft");
    assert!(ray.y < 0.0);
}

#[test]
fn quality_enums_and_gamma_helpers_match_retail_tiers() {
    use crate::renderer::{
        GlareQuality, ShadowCascades, ShadowLightLimit, ShadowResolution, ShadowSoftness,
        TextureAnisotropy, decode_ffxiv_gamma, encode_ffxiv_gamma,
    };

    assert_eq!(ShadowResolution::Low.dir_map_size(), 512);
    assert_eq!(ShadowResolution::Normal.dir_map_size(), 1024);
    assert_eq!(ShadowResolution::High.dir_map_size(), 2048);
    assert_eq!(ShadowResolution::Low.local_primary_size(), 512);
    assert_eq!(ShadowResolution::Normal.local_primary_size(), 1024);
    assert_eq!(ShadowResolution::High.local_primary_size(), 2048);
    assert_eq!(ShadowResolution::Low.local_secondary_size(), 256);
    assert_eq!(ShadowResolution::Normal.local_secondary_size(), 512);
    assert_eq!(ShadowResolution::High.local_secondary_size(), 1024);

    assert_eq!(ShadowSoftness::Weak.pcf_uv_inset_texels(), 0.5);
    assert_eq!(ShadowSoftness::Strong.pcf_uv_inset_texels(), 1.5);
    assert_eq!(ShadowSoftness::Strongest.pcf_uv_inset_texels(), 2.5);

    assert_eq!(ShadowCascades::Off.cascade_count(), 1);
    assert_eq!(ShadowCascades::Normal.cascade_count(), 2);
    assert_eq!(ShadowCascades::Best.cascade_count(), 3);

    assert_eq!(ShadowLightLimit::Low.max_dynamic_shadows(), 8);
    assert_eq!(ShadowLightLimit::Normal.max_dynamic_shadows(), 14);
    assert_eq!(ShadowLightLimit::Maximum.max_dynamic_shadows(), 20);

    assert_eq!(GlareQuality::Off.merge_scale(), 0.0);
    assert!((GlareQuality::Normal.merge_scale() - 0.55).abs() < 1e-6);
    assert_eq!(GlareQuality::High.merge_scale(), 1.0);

    assert_eq!(TextureAnisotropy::X4.max_anisotropy(), 4);
    assert_eq!(TextureAnisotropy::X8.max_anisotropy(), 8);
    assert_eq!(TextureAnisotropy::X16.max_anisotropy(), 16);

    for raw in 0..=100u8 {
        let g = decode_ffxiv_gamma(raw);
        assert!((0.8..=1.2).contains(&g));
        assert_eq!(encode_ffxiv_gamma(g), raw);
    }
}
