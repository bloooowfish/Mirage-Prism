use crate::assets::GameAssets;
use crate::tests::fixtures::game_dir;

#[path = "temporal.rs"]
mod temporal;

#[test]
fn shcd_parse_gtao_and_posteffect() {
    let dir = game_dir();
    if !dir.exists() {
        println!("Skipping: game dir missing");
        return;
    }
    let mut assets = GameAssets::open(dir).unwrap();
    let shcds = [
        "shader/sm5/compute/GtaoPrefilterDepth.shcd",
        "shader/sm5/compute/GtaoMainPass.shcd",
        "shader/sm5/compute/GtaoDenoise.shcd",
        "shader/sm5/compute/GtaoDenoiseLastPass.shcd",
        "shader/sm5/posteffect/ToneMapLut.shcd",
        "shader/sm5/posteffect/ToneMapping.shcd",
        "shader/sm5/posteffect/BrightPassFilterUpdate.shcd",
        "shader/sm5/posteffect/BloomBlur_Linear.shcd",
        "shader/sm5/posteffect/GlareComposite.shcd",
        "shader/sm5/posteffect/ColorFilter.shcd",
        "shader/sm5/posteffect/FXAA.shcd",
    ];
    for path in shcds {
        let bytes = assets.read_bytes(path).unwrap();
        let prog = crate::assets::shcd::ShcdProgram::parse(path, &bytes).unwrap();
        assert_eq!(&prog.bytecode[0..4], b"DXBC", "invalid DXBC in {path}");
    }
}

#[test]
fn shcd_parse_r4_temporal_and_high_gtao() {
    let dir = game_dir();
    if !dir.exists() {
        println!("Skipping: game dir missing");
        return;
    }
    let mut assets = GameAssets::open(dir).unwrap();
    let shcds = [
        "shader/sm5/compute/GtaoMainPass_High.shcd",
        "shader/sm5/compute/ScreenSpaceVelocity.shcd",
        "shader/sm5/compute/GtaoTAA.shcd",
    ];
    for path in shcds {
        let bytes = assets.read_bytes(path).unwrap();
        let prog = crate::assets::shcd::ShcdProgram::parse(path, &bytes).unwrap();
        assert_eq!(&prog.bytecode[0..4], b"DXBC", "invalid DXBC in {path}");
    }
}

#[test]
fn shcd_parse_r5_eye_adaptation() {
    let dir = game_dir();
    if !dir.exists() {
        println!("Skipping test: game dir not present");
        return;
    }
    let mut assets = GameAssets::open(dir).unwrap();
    let shcds = [
        "shader/sm5/posteffect/MeasureLumInitial.shcd",
        "shader/sm5/posteffect/MeasureLumIterative.shcd",
        "shader/sm5/posteffect/MeasureLumFinal.shcd",
        "shader/sm5/posteffect/AdaptLum.shcd",
    ];
    for path in shcds {
        let bytes = assets.read_bytes(path).unwrap();
        let prog = crate::assets::shcd::ShcdProgram::parse(path, &bytes).unwrap();
        assert_eq!(&prog.bytecode[0..4], b"DXBC", "invalid DXBC in {path}");
    }
}

#[test]
fn r9_bloom_order_and_glare_alpha() {
    use crate::renderer::pack_fake_specular_param;
    use glam::Mat4;

    let dirs = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let cols = [[1.0, 2.0, 3.0], [4.0, 5.0, 6.0], [7.0, 8.0, 9.0]];
    let bytes = pack_fake_specular_param(&dirs, &cols, Mat4::IDENTITY);
    assert_eq!(bytes.len(), 96);
    let rows: &[[f32; 4]] = bytemuck::cast_slice(&bytes);
    assert_eq!(rows[0], [-1.0, 0.0, 0.0, 0.0]);
    assert_eq!(rows[1], [1.0, 2.0, 3.0, 0.0]);
    assert_eq!(rows[4], [0.0, 0.0, -1.0, 0.0]);
    assert_eq!(rows[5], [7.0, 8.0, 9.0, 0.0]);

    let dir = game_dir();
    if !dir.exists() {
        println!("Skipping: game dir missing");
        return;
    }
    let mut assets = GameAssets::open(dir).unwrap();
    for path in [
        "shader/sm5/posteffect/BrightPassFilterUpdate.shcd",
        "shader/sm5/posteffect/ToneMapLut.shcd",
        "shader/sm5/posteffect/GlareComposite.shcd",
        "shader/sm5/posteffect/ViewDepth.shcd",
    ] {
        let shcd_bytes = assets.read_bytes(path).unwrap();
        let prog = crate::assets::shcd::ShcdProgram::parse(path, &shcd_bytes).unwrap();
        assert_eq!(&prog.bytecode[0..4], b"DXBC", "invalid DXBC in {path}");
    }
}

#[test]
fn r12_colorfilter_darkblend_8matrix_and_lut() {
    use crate::assets::env::ColorFilterKey;
    use crate::assets::shcd::ShcdProgram;
    use crate::renderer::{
        build_color_filter_matrix, build_dark_filter_matrix, generate_cf_lut_test,
        is_cf_active_test,
    };

    let neutral = ColorFilterKey::default();
    assert!(!is_cf_active_test(&neutral));

    let assert_mat_near = |got: [[f32; 4]; 3], exp: [[f32; 4]; 3], label: &str| {
        for r in 0..3 {
            for c in 0..4 {
                assert!(
                    (got[r][c] - exp[r][c]).abs() < 1e-4,
                    "{label}[{r}][{c}]: got {}, exp {}",
                    got[r][c],
                    exp[r][c]
                );
            }
        }
    };
    let ident = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ];
    assert_mat_near(build_color_filter_matrix(&neutral), ident, "cf_neutral");
    assert_mat_near(build_dark_filter_matrix(&neutral), ident, "dark_neutral");

    let lut_id = generate_cf_lut_test(0.0, 1.0, 0.0, 0.0);
    for (i, &b) in lut_id.iter().enumerate() {
        assert_eq!(b, i as u8, "identity LUT mismatch at {i}");
    }

    let mut cf_hue = ColorFilterKey {
        hue: 180.0,
        ..Default::default()
    };
    assert!(is_cf_active_test(&cf_hue));
    let m_hue = build_color_filter_matrix(&cf_hue);
    let neg13 = -1.0 / 3.0;
    let pos23 = 2.0 / 3.0;
    assert_mat_near(
        m_hue,
        [
            [neg13, pos23, pos23, 0.0],
            [pos23, neg13, pos23, 0.0],
            [pos23, pos23, neg13, 0.0],
        ],
        "hue_180",
    );

    cf_hue.hue = 0.0;
    let cf_sat = ColorFilterKey {
        saturation: 0.5,
        ..cf_hue
    };
    let m_sat = build_color_filter_matrix(&cf_sat);
    assert!(m_sat[0][0] > 1.0 && m_sat[0][1] < 0.0);
    assert!((m_sat[0][0] + m_sat[0][1] + m_sat[0][2] - 1.0).abs() < 1e-4);

    let cf_bri = ColorFilterKey {
        brightness: 0.2,
        ..ColorFilterKey::default()
    };
    assert_mat_near(
        build_color_filter_matrix(&cf_bri),
        [
            [0.8, 0.0, 0.0, 0.2],
            [0.0, 0.8, 0.0, 0.2],
            [0.0, 0.0, 0.8, 0.2],
        ],
        "bri_0.2",
    );

    let cf_con = ColorFilterKey {
        contrast: 0.5,
        ..ColorFilterKey::default()
    };
    assert_mat_near(
        build_color_filter_matrix(&cf_con),
        [
            [2.0, 0.0, 0.0, -0.5],
            [0.0, 2.0, 0.0, -0.5],
            [0.0, 0.0, 2.0, -0.5],
        ],
        "con_0.5",
    );

    let cf_sepia = ColorFilterKey {
        sepia: 1.0,
        ..ColorFilterKey::default()
    };
    assert_mat_near(
        build_color_filter_matrix(&cf_sepia),
        [
            [0.393, 0.769, 0.189, 0.0],
            [0.349, 0.686, 0.168, 0.0],
            [0.272, 0.534, 0.131, 0.0],
        ],
        "sepia_1",
    );

    let cf_mono = ColorFilterKey {
        grayscale: 1.0,
        ..ColorFilterKey::default()
    };
    assert_mat_near(
        build_color_filter_matrix(&cf_mono),
        [
            [0.29891, 0.58661, 0.11448, 0.0],
            [0.29891, 0.58661, 0.11448, 0.0],
            [0.29891, 0.58661, 0.11448, 0.0],
        ],
        "mono_1",
    );

    let cf_inv = ColorFilterKey {
        negative: 1.0,
        ..ColorFilterKey::default()
    };
    assert_mat_near(
        build_color_filter_matrix(&cf_inv),
        [
            [-1.0, 0.0, 0.0, 1.0],
            [0.0, -1.0, 0.0, 1.0],
            [0.0, 0.0, -1.0, 1.0],
        ],
        "invert_1",
    );

    let cf_dark = ColorFilterKey {
        dark_saturation: -0.5,
        ..ColorFilterKey::default()
    };
    assert!(is_cf_active_test(&cf_dark));
    let m_dark = build_dark_filter_matrix(&cf_dark);
    assert!(m_dark[0][0] < 1.0 && m_dark[0][1] > 0.0);

    let lut_curve = generate_cf_lut_test(0.1, 0.9, 0.25, -0.25);
    assert_eq!(lut_curve[0], 0);
    assert_eq!(lut_curve[255], 255);
    assert_ne!(lut_curve, lut_id);

    let dir = game_dir();
    if !dir.exists() {
        println!("Skipping SqPack PostEffect shcd check: game dir missing");
        return;
    }
    let mut assets = GameAssets::open(dir).unwrap();
    for path in [
        "shader/sm5/posteffect/ColorFilter_DarkBlend.shcd",
        "shader/sm5/posteffect/Fog_GU.shcd",
        "shader/sm5/posteffect/ToneAdjust.shcd",
    ] {
        let bytes = assets.read_bytes(path).unwrap();
        let prog = ShcdProgram::parse(path, &bytes).unwrap();
        assert_eq!(&prog.bytecode[0..4], b"DXBC", "invalid DXBC in {path}");
    }
}

#[test]
fn r13_posteffect_shcd_and_glare_params() {
    use crate::assets::shcd::ShcdProgram;
    use crate::renderer::{pack_glare_source_param_test, pack_vignetting_param_test};
    use glam::Mat4;

    let mut inv = Mat4::IDENTITY;
    inv.w_axis = glam::Vec4::new(1.5, -2.0, 0.25, 1.0);
    let raw = pack_glare_source_param_test(inv, 0.75, 0.0, 1280.0, 720.0);
    assert_eq!(raw.len(), 96);

    let f = |idx: usize| -> f32 {
        let off = idx * 4;
        f32::from_le_bytes([raw[off], raw[off + 1], raw[off + 2], raw[off + 3]])
    };
    // write_mat4_rows stores matrix rows; column 3 (translation) lands in elements 3, 7, 11, 15.
    assert!((f(0) - 1.0).abs() < 1e-6);
    assert!((f(3) - 1.5).abs() < 1e-6);
    assert!((f(7) + 2.0).abs() < 1e-6);
    assert!((f(11) - 0.25).abs() < 1e-6);
    assert!((f(15) - 1.0).abs() < 1e-6);
    // row 4: [prev_weight, prev_range_scale.max(0.01), 1.0, 1.0]
    assert!((f(16) - 0.75).abs() < 1e-6);
    assert!((f(17) - 0.01).abs() < 1e-6);
    assert!((f(18) - 1.0).abs() < 1e-6);
    assert!((f(19) - 1.0).abs() < 1e-6);
    // row 5: [1.0, 1.0, 1.0 - 0.5 / w, 1.0 - 0.5 / h]
    assert!((f(20) - 1.0).abs() < 1e-6);
    assert!((f(21) - 1.0).abs() < 1e-6);
    assert!((f(22) - (1.0 - 0.5 / 1280.0)).abs() < 1e-6);
    assert!((f(23) - (1.0 - 0.5 / 720.0)).abs() < 1e-6);

    let vig = pack_vignetting_param_test(1280.0, 720.0, 1.5);
    assert!((vig[0][2] - 0.55).abs() < 1e-6);
    assert!((vig[0][3] - 0.825).abs() < 1e-6);
    assert_eq!(vig[1], [0.0, 0.0, 0.0, 1.0]);
    let vig_clamped = pack_vignetting_param_test(1280.0, 720.0, 5.0);
    assert!((vig_clamped[0][3] - 1.1).abs() < 1e-6);

    let dir = game_dir();
    if !dir.exists() {
        println!("Skipping R13 SqPack shcd check: game dir missing");
        return;
    }
    let mut assets = GameAssets::open(dir).unwrap();
    for path in [
        "shader/sm5/posteffect/GlareSource.shcd",
        "shader/sm5/posteffect/GlareMerge.shcd",
        "shader/sm5/posteffect/SoftFocus.shcd",
        "shader/sm5/posteffect/FXAALuma.shcd",
        "shader/sm5/posteffect/Vignetting.shcd",
        "shader/sm5/posteffect/Saturate.shcd",
        "shader/sm5/posteffect/ChromaticAberration.shcd",
    ] {
        let bytes = assets.read_bytes(path).unwrap();
        let prog = ShcdProgram::parse(path, &bytes).unwrap();
        assert_eq!(&prog.bytecode[0..4], b"DXBC", "invalid DXBC in {path}");
    }
}

#[test]
fn r19_native_viewdepth_and_hdr_scale_ema() {
    use crate::assets::shcd::ShcdProgram;
    use crate::renderer::camera::pack_common_parameter_scaled;
    use crate::renderer::{pack_view_depth_factor_test, step_hdr_scale_ema_test};

    let f = pack_view_depth_factor_test(0.1, 500.0);
    let d_near = 1.0 / (1.0 * f[1] + f[0]);
    let d_far = 1.0 / (0.0 * f[1] + f[0]);
    assert!((d_near - 0.1).abs() < 1e-4, "d_near={d_near}");
    assert!((d_far - 500.0).abs() < 1e-3, "d_far={d_far}");
    assert!(f[3] < 500.0 && f[3] > 490.0, "sky cutoff={}", f[3]);
    let z_10 = (0.1 * 500.0 / 10.0 - 0.1) / (500.0 - 0.1);
    let d_10 = 1.0 / (z_10 * f[1] + f[0]);
    assert!((d_10 - 10.0).abs() < 1e-3, "d_10={d_10}");

    let (ema0, hs0, ml0) = step_hdr_scale_ema_test(None, 1.0);
    assert!((ema0 - 1.0).abs() < 1e-6);
    assert!((hs0 - 0.7).abs() < 1e-6);
    assert!((ml0 - (1.0 / 0.7)).abs() < 1e-5);

    let (ema1, hs1, ml1) = step_hdr_scale_ema_test(Some(ema0), 2.0);
    assert!((ema1 - 1.1).abs() < 1e-6);
    assert!((hs1 - (1.1f32.sqrt() * 0.7)).abs() < 1e-5);
    assert!((ml1 - 1.0 / hs1).abs() < 1e-5);

    let (_, hs_low, _) = step_hdr_scale_ema_test(None, 0.001);
    assert!((hs_low - 0.1).abs() < 1e-6, "low clamp={hs_low}");
    let (_, hs_hi, _) = step_hdr_scale_ema_test(None, 100.0);
    assert!((hs_hi - 2.0).abs() < 1e-6, "high clamp={hs_hi}");

    let cb = pack_common_parameter_scaled(1280.0, 720.0, 1.0, 0.75, [0.05, 0.30]);
    let hs_cb = f32::from_le_bytes(cb[48..52].try_into().unwrap());
    let inv_cb = f32::from_le_bytes(cb[52..56].try_into().unwrap());
    assert!((hs_cb - 0.75).abs() < 1e-6);
    assert!((inv_cb - (1.0 / 0.75)).abs() < 1e-5);

    let game = game_dir();
    if !game.exists() {
        println!("Skipping SqPack part: game dir not present");
        return;
    }
    let mut assets = GameAssets::open(game).expect("open GameAssets");
    let vd_bytes = assets
        .read_bytes("shader/sm5/posteffect/ViewDepth.shcd")
        .expect("read ViewDepth.shcd");
    let vd_prog =
        ShcdProgram::parse("shader/sm5/posteffect/ViewDepth.shcd", &vd_bytes).expect("parse");
    assert!(vd_prog.bytecode.starts_with(b"DXBC"));
}

#[test]
fn r19_dof_shcd_chain_load_and_params() {
    use glam::Mat4;

    use crate::assets::shcd::ShcdProgram;
    use crate::renderer::{
        DOF_SHCD_PATHS, dof_disc_offsets_16, dof_upscale_offsets_4, pack_dof_weight_param,
    };

    let cb_wide = pack_dof_weight_param(5.0, 1.4, 0.1, 500.0, Mat4::IDENTITY, 0.7, 1280.0, 720.0);
    let cb_narrow = pack_dof_weight_param(5.0, 8.0, 0.1, 500.0, Mat4::IDENTITY, 0.7, 1280.0, 720.0);
    let read_f4 = |buf: &[u8; 192], row: usize| -> [f32; 4] {
        std::array::from_fn(|c| {
            let o = row * 16 + c * 4;
            f32::from_le_bytes(buf[o..o + 4].try_into().unwrap())
        })
    };
    let coc_wide = read_f4(&cb_wide, 0);
    let coc_narrow = read_f4(&cb_narrow, 0);
    let proj_row = read_f4(&cb_wide, 1);
    let lut_row = read_f4(&cb_wide, 9);
    assert!((proj_row[0] - (0.1 * 500.0 / 499.9)).abs() < 1e-4);
    assert!((lut_row[1] - 100.0).abs() < 1e-4);

    let eval_coc = |c: [f32; 4], d: f32| -> f32 {
        let mag = (((d - c[0]).abs() / d) * c[1] - 1.0).max(0.0) * c[2];
        if d < c[0] { -mag } else { mag }
    };
    assert_eq!(eval_coc(coc_wide, 5.0), 0.0);
    assert!(eval_coc(coc_wide, 2.0) < -0.1);
    assert!(eval_coc(coc_wide, 12.0) > eval_coc(coc_narrow, 12.0));

    let disc = dof_disc_offsets_16(1.0 / 320.0, 1.0 / 180.0, 1.0);
    assert_eq!(disc.len(), 8);
    assert!(disc.iter().flatten().all(|v| v.is_finite()));
    let sum_dx: f32 = disc.iter().map(|r| r[0] + r[2]).sum();
    let sum_dy: f32 = disc.iter().map(|r| r[1] + r[3]).sum();
    assert!(sum_dx.abs() < 1e-5 && sum_dy.abs() < 1e-5);

    let up = dof_upscale_offsets_4(1.0 / 320.0, 1.0 / 180.0);
    assert!(up.iter().flatten().all(|v| v.is_finite()));

    let game = game_dir();
    if !game.exists() {
        println!("Skipping SqPack part: game dir not present");
        return;
    }
    let mut assets = GameAssets::open(game).expect("open GameAssets");
    for path in DOF_SHCD_PATHS.into_iter().chain([
        "shader/sm5/posteffect/VSSampling4.shcd",
        "shader/sm5/posteffect/VSSampling16.shcd",
        "shader/sm5/posteffect/DownScale2x2_Linear.shcd",
    ]) {
        let b = assets.read_bytes(path).expect("read DoF SHCD");
        let prog = ShcdProgram::parse(path, &b).expect("parse DoF SHCD");
        assert!(prog.bytecode.starts_with(b"DXBC"), "invalid DXBC in {path}");
    }
}

#[test]
fn r19_motionblur_and_output_lut_load() {
    use crate::assets::shcd::ShcdProgram;
    use crate::renderer::{
        CINEMATIC_SHCD_PATHS, OUTPUT_LUT_PATHS_TEST, pack_halo_param, pack_radial_blur_param,
        parse_output_lut_3d_bgrx,
    };

    let rb = pack_radial_blur_param([0.5, 0.4], 0.8, 0.2);
    assert!((rb[0] - 0.5).abs() < 1e-6 && (rb[2] - 0.8).abs() < 1e-6);
    let halo = pack_halo_param(16.0 / 9.0, [0.5, 0.3], [1.0, 0.8, 0.5], 0.25);
    assert!((halo[2][0] - 0.25).abs() < 1e-6 && (halo[2][2] - 0.125).abs() < 1e-6);

    let game = game_dir();
    if !game.exists() {
        println!("Skipping SqPack part: game dir not present");
        return;
    }
    let mut assets = GameAssets::open(game).expect("open GameAssets");

    for path in CINEMATIC_SHCD_PATHS {
        let b = assets.read_bytes(path).expect("read cinematic SHCD");
        let prog = ShcdProgram::parse(path, &b).expect("parse cinematic SHCD");
        assert!(prog.bytecode.starts_with(b"DXBC"), "invalid DXBC in {path}");
    }

    for path in OUTPUT_LUT_PATHS_TEST {
        let b = assets.read_bytes(path).expect("read output LUT tex");
        let (w, h, d, rgba) = parse_output_lut_3d_bgrx(&b).expect("parse 3D LUT");
        assert_eq!((w, h, d), (16, 16, 16), "expected 16^3 LUT for {path}");
        assert_eq!(rgba.len(), 16 * 16 * 16 * 4);
        assert_eq!(
            &rgba[0..4],
            &[0, 0, 0, 255],
            "origin black mismatch in {path}"
        );
        // Entry (x=15, y=0, z=0) is saturated red input in LUT space
        let red_off = 15 * 4;
        assert!(
            rgba[red_off] > rgba[red_off + 1],
            "expected R > G after BGRX->RGBA swizzle at pure-red entry in {path}: {:?}",
            &rgba[red_off..red_off + 4]
        );
    }
    // Verify -output_lut_d differs from identity at green corner (x=0, y=15, z=0) or red corner (x=15,y=0,z=0)
    let d_bytes = assets.read_bytes(OUTPUT_LUT_PATHS_TEST[0]).unwrap();
    let (_, _, _, d_rgba) = parse_output_lut_3d_bgrx(&d_bytes).unwrap();
    assert_ne!(&d_rgba[15 * 4..15 * 4 + 3], &[255, 0, 0]);
}

#[test]
fn retail_post_tonemap_and_ldr_target_formats() {
    use windows::Win32::Graphics::Dxgi::Common::{
        DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT,
    };

    use crate::renderer::posteffect::{POST_HDR_FORMAT, POST_LDR_FORMAT};

    assert_eq!(POST_HDR_FORMAT, DXGI_FORMAT_R16G16B16A16_FLOAT);
    assert_eq!(POST_LDR_FORMAT, DXGI_FORMAT_R8G8B8A8_UNORM);
}
