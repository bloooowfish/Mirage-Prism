use crate::assets::GameAssets;
use crate::assets::shpk::PASS_G_OPAQUE;
use crate::assets::shpk::ShpkPackage;
use crate::tests::fixtures::game_dir;

#[test]
#[expect(
    clippy::cognitive_complexity,
    reason = "remediation: keep per-texture assertions together through the test-module migration"
)]
fn r11_system_textures_9_loaded() {
    use crate::renderer::SYSTEM_TEXTURE_PATHS;
    use crate::renderer::omni_shadow::{TETRA_FACES, d3d11_cubemap_face_dir};
    use physis::ReadableFile;
    use physis::tex::{Texture, TextureAttribute, TextureFormat};

    let dir = game_dir();
    if !dir.exists() {
        println!("Skipping: game dir missing");
        return;
    }
    let mut assets = GameAssets::open(dir).unwrap();
    assert_eq!(SYSTEM_TEXTURE_PATHS.len(), 9);
    for path in SYSTEM_TEXTURE_PATHS {
        let bytes = assets.read_bytes(path).unwrap();
        let tex = Texture::from_existing(physis::Platform::Win32, &bytes).unwrap();
        match path {
            p if p.ends_with("-caustics.tex") => {
                assert_eq!(tex.attribute, TextureAttribute::TEXTURE_TYPE3_D);
                assert_eq!(tex.format, TextureFormat::L8_UNORM);
                assert_eq!((tex.width, tex.height, tex.depth), (256, 256, 32));
            }
            p if p.ends_with("-caustics02.tex") => {
                assert_eq!(tex.format, TextureFormat::B8G8R8A8_UNORM);
                assert_eq!((tex.width, tex.height), (1024, 1024));
            }
            p if p.ends_with("-fresnel.tex") => {
                assert_eq!(tex.format, TextureFormat::A8_UNORM);
                assert_eq!((tex.width, tex.height), (64, 64));
            }
            p if p.ends_with("-distortion.tex") => {
                assert_eq!(tex.format, TextureFormat::BC1_UNORM);
                assert_eq!((tex.width, tex.height), (256, 256));
            }
            p if p.ends_with("-noise.tex") => {
                assert_eq!(tex.format, TextureFormat::B8G8R8A8_UNORM);
                assert_eq!((tex.width, tex.height), (128, 128));
            }
            p if p.ends_with("-omni_shadow_index_table.tex") => {
                assert_eq!(tex.attribute, TextureAttribute::TEXTURE_TYPE_CUBE);
                assert_eq!(tex.format, TextureFormat::B4G4R4A4_UNORM);
                assert_eq!((tex.width, tex.height), (128, 128));
                let slice0 = tex.slice(0, 0).unwrap();
                let w = tex.width as usize;
                let h = tex.height as usize;
                let face_bytes = w * h * 2;
                let mut centroids = [glam::Vec3::ZERO; 4];
                for face in 0..6usize {
                    let src = &tex.data
                        [slice0.start + face * face_bytes..slice0.start + (face + 1) * face_bytes];
                    for y in 0..h {
                        let v = ((y as f32 + 0.5) / h as f32) * 2.0 - 1.0;
                        for x in 0..w {
                            let u = ((x as f32 + 0.5) / w as f32) * 2.0 - 1.0;
                            let o = (y * w + x) * 2;
                            let val = u16::from_le_bytes([src[o], src[o + 1]]);
                            // LE B4G4R4A4: B=[0..4], G=[4..8], R=[8..12], A=[12..16]
                            let ch = [
                                ((val >> 8) & 0xF) as f32 / 15.0,  // R = face 0
                                ((val >> 4) & 0xF) as f32 / 15.0,  // G = face 1
                                (val & 0xF) as f32 / 15.0,         // B = face 2
                                ((val >> 12) & 0xF) as f32 / 15.0, // A = face 3
                            ];
                            let dir_v = d3d11_cubemap_face_dir(face, u, v);
                            for k in 0..4 {
                                centroids[k] += dir_v * ch[k];
                            }
                        }
                    }
                }
                for (k, c) in centroids.iter().enumerate() {
                    let norm_c = c.normalize();
                    assert!(
                        norm_c.dot(TETRA_FACES[k]) > 0.999,
                        "TETRA_FACES[{k}] mismatch: expected {:?}, got {:?}",
                        norm_c,
                        TETRA_FACES[k]
                    );
                }
            }
            p if p.ends_with("-sss_kernel_ssst.tex") => {
                assert_eq!(tex.format, TextureFormat::R16G16B16A16_FLOAT);
                assert_eq!((tex.width, tex.height), (32, 64));
            }
            p if p.ends_with("-dither.tex") => {
                assert_eq!(tex.format, TextureFormat::A8_UNORM);
                assert_eq!((tex.width, tex.height), (4, 4));
            }
            p if p.ends_with("-bn_64_00.tex") => {
                assert_eq!(tex.format, TextureFormat::B8G8R8A8_UNORM);
                assert_eq!((tex.width, tex.height), (64, 64));
            }
            _ => unreachable!(),
        }
    }
}

#[test]
fn r11_water_shpk_3pass_and_304b_param() {
    use crate::assets::shpk::{
        PASS_G_SEMITRANSPARENCY, PASS_LIGHTING_SEMITRANSPARENCY, PASS_SHADOW, PASS_WATER,
        ShpkPackage, WATER_KEY_GET_RLR, WATER_VAL_RLR_ON,
    };
    use crate::renderer::{pack_water_parameter, pack_water_parameter_ex};

    let bytes_off = pack_water_parameter(1280.0, 720.0, 1.5);
    let rows_off: [[f32; 4]; 19] = bytemuck::pod_read_unaligned(&bytes_off);
    assert_eq!(rows_off[6], [0.0; 4]);
    assert_eq!(rows_off[7], [1.0 / 128.0, 1.0 / 128.0, 128.0, 128.0]);

    let bytes_on = pack_water_parameter_ex(1280.0, 720.0, 1.5, true);
    let rows_on: [[f32; 4]; 19] = bytemuck::pod_read_unaligned(&bytes_on);
    assert_eq!(rows_on[6], [1.0, 1.0, 0.0, 0.0]);
    assert_eq!(rows_on[10], [1.0; 4]);

    let dir = game_dir();
    if !dir.exists() {
        println!("Skipping SqPack water.shpk half: game dir missing");
        return;
    }
    let mut assets = GameAssets::open(dir).unwrap();
    let shpk_bytes = assets.read_bytes("shader/sm5/shpk/water.shpk").unwrap();
    let pkg = ShpkPackage::parse("shader/sm5/shpk/water.shpk", &shpk_bytes).unwrap();

    let main_p = pkg.select_main_pass(&[]).unwrap();
    assert_eq!(main_p.pass_id, PASS_WATER);
    assert_ne!(main_p.pass_id, PASS_SHADOW);

    let g_semi = pkg
        .select_pass_by_id(&[], &[], PASS_G_SEMITRANSPARENCY)
        .unwrap();
    let g_semi_ps = &pkg.pixel_shaders[g_semi.ps_index as usize];
    assert_eq!(
        crate::renderer::dxbc_ps_output_count(&g_semi_ps.bytecode),
        2
    );

    let _l_semi = pkg
        .select_pass_by_id(&[], &[], PASS_LIGHTING_SEMITRANSPARENCY)
        .unwrap();

    let rlr_off = pkg.select_pass_by_id(&[], &[], PASS_WATER).unwrap();
    let rlr_off_ps = &pkg.pixel_shaders[rlr_off.ps_index as usize];
    assert!(
        !rlr_off_ps
            .textures
            .iter()
            .any(|t| t.name == "g_SamplerReflectionMap")
    );

    let rlr_on = pkg
        .select_pass_by_id(&[(WATER_KEY_GET_RLR, WATER_VAL_RLR_ON)], &[], PASS_WATER)
        .unwrap();
    let rlr_on_ps = &pkg.pixel_shaders[rlr_on.ps_index as usize];
    assert!(
        rlr_on_ps
            .textures
            .iter()
            .any(|t| t.name == "g_SamplerReflectionMap")
    );
}

#[test]
fn r11_ssr_reflection_param_80b_and_144b() {
    use crate::assets::shcd::ShcdProgram;
    use crate::renderer::{pack_general_reflection_param, pack_water_reflection_param};

    let gen_cb = pack_general_reflection_param(640.0, 360.0, 3, 2.5, 0.8, true);
    let gen_rows: [[f32; 4]; 5] = bytemuck::pod_read_unaligned(&gen_cb);
    assert_eq!(gen_rows[1], [16.0, 32.0, 1.0 / 16.0, 0.5]);
    assert_eq!(gen_rows[2][1], 2.5);
    assert_eq!(gen_rows[2][2].to_bits(), 3);
    assert_eq!(gen_rows[2][3], 0.8);
    assert_eq!(gen_rows[4][2], 1.0);

    let wat = pack_water_reflection_param(1280.0, 720.0, 640.0, 360.0, 0);
    let wat_rows: [[f32; 4]; 9] = bytemuck::pod_read_unaligned(&wat);
    assert!((wat_rows[0][0] - 1.0 / 640.0).abs() < 1e-7);
    assert!((wat_rows[1][0] - 1.0 / 1280.0).abs() < 1e-7);
    let weight_sum: f32 = wat_rows[5].iter().sum::<f32>() + wat_rows[6].iter().sum::<f32>();
    assert!((weight_sum - 0.5).abs() < 1e-5, "sum={weight_sum}");
    assert_eq!(wat_rows[8][0].to_bits(), 0);

    let dir = game_dir();
    if !dir.exists() {
        println!("Skipping SqPack SSR shcd half: game dir missing");
        return;
    }
    let mut assets = GameAssets::open(dir).unwrap();
    let paths = [
        "shader/sm5/compute/CreateHierarchicalZ.shcd",
        "shader/sm5/shcd/ReflectionVS.shcd",
        "shader/sm5/shcd/ReflectionNormalPS.shcd",
        "shader/sm5/shcd/ReflectionMaskPS.shcd",
        "shader/sm5/shcd/ReflectionRaytracingPS.shcd",
        "shader/sm5/shcd/ReflectionBlurXPS.shcd",
        "shader/sm5/shcd/ReflectionBlurYPS.shcd",
        "shader/sm5/shcd/ReflectionDistortionPS.shcd",
        "shader/sm5/shcd/ReflectionMergeVS.shcd",
        "shader/sm5/shcd/ReflectionMergePS.shcd",
        "shader/sm5/shcd/WaterReflectionVS.shcd",
        "shader/sm5/shcd/WaterReflectionMaskLowPS.shcd",
        "shader/sm5/shcd/WaterReflectionMaskHighPS.shcd",
        "shader/sm5/shcd/WaterRaytracingLowPS.shcd",
        "shader/sm5/shcd/WaterRaytracingHighPS.shcd",
        "shader/sm5/shcd/WaterReflectionFirstBlurXVS.shcd",
        "shader/sm5/shcd/WaterReflectionFirstBlurYVS.shcd",
        "shader/sm5/shcd/WaterReflectionFirstBlurPS.shcd",
        "shader/sm5/shcd/WaterReflectionBlurMergeVS.shcd",
        "shader/sm5/shcd/WaterReflectionBlurMergePS.shcd",
    ];
    for path in paths {
        let bytes = assets.read_bytes(path).unwrap();
        let prog = ShcdProgram::parse(path, &bytes).unwrap();
        assert_eq!(&prog.bytecode[0..4], b"DXBC", "invalid DXBC in {path}");
    }
}

#[test]
fn r14_waving_wetness_ca_and_shpk() {
    use crate::assets::shcd::ShcdProgram;
    use crate::assets::shpk::PASS_BG_GLASS;
    use crate::renderer::{
        pack_chromatic_aberration_params_test, pack_waving_param, pack_wetness_param,
    };
    use glam::{Mat4, Vec3};

    let read_f32 = |buf: &[u8], idx: usize| -> f32 {
        let off = idx * 4;
        f32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
    };

    let wav_in = pack_waving_param(Vec3::X, 1.5, true, Mat4::IDENTITY, 0.0);
    assert_eq!(wav_in.len(), 48);
    assert!((read_f32(&wav_in, 0) - 0.75).abs() < 1e-6);
    assert!((read_f32(&wav_in, 5) - 1.0).abs() < 1e-6);
    let amp_in = read_f32(&wav_in, 8);
    assert!((amp_in - 1.5 * 0.035).abs() < 1e-6);
    assert!((read_f32(&wav_in, 9) - amp_in * 1.25).abs() < 1e-6);

    let wav_out = pack_waving_param(Vec3::X, 1.5, false, Mat4::IDENTITY, 0.0);
    assert!((read_f32(&wav_out, 8) - 1.5 * 0.14).abs() < 1e-6);

    let wet = pack_wetness_param(0.6, 0.25);
    assert_eq!(wet.len(), 32);
    assert!((read_f32(&wet, 0) - 0.6).abs() < 1e-6);
    assert!((read_f32(&wet, 1) - 0.25).abs() < 1e-6);
    assert!((read_f32(&wet, 4) - 0.0).abs() < 1e-6);

    let (ca0, ca1) = pack_chromatic_aberration_params_test(0.5);
    assert_eq!(ca0.len(), 48);
    assert_eq!(ca1.len(), 96);
    assert!((read_f32(&ca0, 11) - 0.5).abs() < 1e-6);
    assert!((read_f32(&ca1, 0) - 1.004).abs() < 1e-6);
    assert!((read_f32(&ca1, 8) - 1.0).abs() < 1e-6);
    assert!((read_f32(&ca1, 16) - 0.996).abs() < 1e-6);

    let dir = game_dir();
    if !dir.exists() {
        println!("Skipping R14 SqPack check: game dir missing");
        return;
    }
    let mut assets = GameAssets::open(dir).unwrap();
    let copy_env_bytes = assets
        .read_bytes("shader/sm5/compute/CopyEnvLocation.shcd")
        .unwrap();
    let copy_env_prog =
        ShcdProgram::parse("shader/sm5/compute/CopyEnvLocation.shcd", &copy_env_bytes).unwrap();
    assert_eq!(&copy_env_prog.bytecode[0..4], b"DXBC");

    let glass_bytes = assets.read_bytes("shader/sm5/shpk/bgglass.shpk").unwrap();
    let glass = ShpkPackage::parse("shader/sm5/shpk/bgglass.shpk", &glass_bytes).unwrap();
    let pass = glass
        .select_main_pass(&[])
        .expect("bgglass main pass selection");
    assert_eq!(pass.pass_id, PASS_BG_GLASS);
}

#[test]
fn r18_water_caustics_and_params() {
    use crate::assets::env::ZoneEnvironment;
    use crate::assets::shcd::ShcdProgram;
    use crate::renderer::{pack_caustics_material_param, pack_water_parameter_dynamic};

    let eval = ZoneEnvironment::default().evaluate(12.0);
    let dyn_full = pack_water_parameter_dynamic(1280.0, 720.0, 2.5, true, &eval, 1.0);
    let dyn_dim = pack_water_parameter_dynamic(1280.0, 720.0, 2.5, true, &eval, 0.0);
    let read_f32 =
        |buf: &[u8], off: usize| f32::from_le_bytes(buf[off..off + 4].try_into().unwrap());
    assert!((read_f32(&dyn_full, 0) - 2.5).abs() < 1e-5);
    assert!(read_f32(&dyn_full, 16 * 16 + 8) > read_f32(&dyn_dim, 16 * 16 + 8));
    assert!(read_f32(&dyn_full, 17 * 16) > read_f32(&dyn_dim, 17 * 16));

    let mat_cb = pack_caustics_material_param([0.4, 0.7, 0.9], 0.01, 0.005);
    assert!((read_f32(&mat_cb, 0) - 0.4).abs() < 1e-5);
    assert!((read_f32(&mat_cb, 12) - 0.01).abs() < 1e-5);
    assert!((read_f32(&mat_cb, 16) - 0.005).abs() < 1e-5);

    let game = game_dir();
    if !game.exists() {
        println!("Skipping SqPack part: game dir not present");
        return;
    }
    let mut assets = GameAssets::open(game).expect("open GameAssets");

    let wc_bytes = assets
        .read_bytes("shader/sm5/shpk/watercaustics.shpk")
        .expect("read watercaustics.shpk");
    let wc_pkg = ShpkPackage::parse("shader/sm5/shpk/watercaustics.shpk", &wc_bytes)
        .expect("parse watercaustics.shpk");
    assert_eq!(wc_pkg.vertex_shaders.len(), 1);
    assert_eq!(wc_pkg.pixel_shaders.len(), 2);
    assert_eq!(wc_pkg.geometry_shaders.len(), 2);
    assert_eq!(wc_pkg.nodes[0].passes[0].gs_index, 0);
    assert_eq!(wc_pkg.nodes[1].passes[0].gs_index, 1);

    for path in [
        "shader/sm5/shcd/WaterCausticsDepthDownsampPS.shcd",
        "shader/sm5/shcd/WaterCausticsRenderVS.shcd",
        "shader/sm5/shcd/WaterCausticsRenderPS.shcd",
        "shader/sm5/shcd/WaterCausticsBlurPS.shcd",
        "shader/sm5/shcd/WaterCausticsAddVS.shcd",
        "shader/sm5/shcd/WaterCausticsAddPS.shcd",
    ] {
        let b = assets.read_bytes(path).expect("read WaterCaustics shcd");
        let prog = ShcdProgram::parse(path, &b).expect("parse WaterCaustics shcd");
        assert!(prog.bytecode.starts_with(b"DXBC"), "invalid DXBC in {path}");
    }
}

#[test]
fn r18_bluenoise_16_and_movable_velocity() {
    use glam::Mat4;
    use physis::ReadableFile;
    use physis::tex::Texture;

    use crate::assets::shpk::{
        BG_KEY_APPLY_DITHER_CLIP, BG_KEY_GET_VELOCITY, BG_VAL_DITHER_CLIP_ON,
        BG_VAL_VELOCITY_MOVABLE, build_bg_scene_overrides,
    };
    use crate::assets::xiv_crc;
    use crate::renderer::camera::pack_camera_parameter;
    use crate::renderer::gpu_cache::{CbRole, SysTexRole};
    use crate::renderer::{BLUE_NOISE_PATHS, dxbc_ps_uses_discard, pack_decal_parameter};

    let cam = pack_camera_parameter(
        Mat4::IDENTITY,
        Mat4::IDENTITY,
        Mat4::IDENTITY,
        Mat4::IDENTITY,
        [0.01, -0.02],
        [0.002, 0.004],
    );
    let r58_off = 58 * 16;
    let jz = f32::from_le_bytes(cam[r58_off + 8..r58_off + 12].try_into().unwrap());
    let jw = f32::from_le_bytes(cam[r58_off + 12..r58_off + 16].try_into().unwrap());
    assert!((jz - 0.5 * (0.01 - 0.002)).abs() < 1e-6);
    assert!((jw - (-0.5 * (-0.02 - 0.004))).abs() < 1e-6);

    let dec = pack_decal_parameter(Mat4::IDENTITY, Mat4::IDENTITY, Mat4::IDENTITY);
    let m_param_y = f32::from_le_bytes(dec[14 * 16 + 4..14 * 16 + 8].try_into().unwrap());
    assert!((m_param_y - 1.0).abs() < 1e-6);

    let game = game_dir();
    if !game.exists() {
        println!("Skipping SqPack part: game dir not present");
        return;
    }
    let mut assets = GameAssets::open(game).expect("open GameAssets");

    for path in BLUE_NOISE_PATHS {
        let bytes = assets.read_bytes(path).expect("read blue noise tex");
        let tex =
            Texture::from_existing(physis::Platform::Win32, &bytes).expect("parse blue noise tex");
        assert_eq!(tex.width, 64, "expected 64x64 for {path}");
        assert_eq!(tex.height, 64, "expected 64x64 for {path}");
    }

    let bg_bytes = assets
        .read_bytes("shader/sm5/shpk/bg.shpk")
        .expect("read bg.shpk");
    let bg_pkg = ShpkPackage::parse("shader/sm5/shpk/bg.shpk", &bg_bytes).expect("parse bg.shpk");
    let subview = [xiv_crc("Default"), xiv_crc("SUB_VIEW_MAIN")];

    let ov_mov = build_bg_scene_overrides(0x01, false, false, true);
    assert!(
        ov_mov.contains(&(BG_KEY_GET_VELOCITY, BG_VAL_VELOCITY_MOVABLE)),
        "expected movable velocity key in overrides"
    );
    assert!(
        bg_pkg
            .select_node_with_scene_keys(&ov_mov, &[], subview)
            .is_some(),
        "expected exact movable bg node"
    );
    let mov_pass = bg_pkg
        .select_main_pass_with_scene_keys(&ov_mov, &[])
        .expect("select movable bg pass");
    let mov_vs = &bg_pkg.vertex_shaders[mov_pass.vs_index as usize];
    assert!(
        mov_vs
            .cbs
            .iter()
            .any(|cb| CbRole::from_name(&cb.name) == CbRole::PrevInstancing),
        "expected g_PreviousInstancingData on movable bg VS"
    );

    let ov_dither = build_bg_scene_overrides(0x01, false, true, false);
    assert!(
        ov_dither.contains(&(BG_KEY_APPLY_DITHER_CLIP, BG_VAL_DITHER_CLIP_ON)),
        "expected dither clip key in overrides"
    );
    let dit_pass = bg_pkg
        .select_main_pass_with_scene_keys(&ov_dither, &[])
        .expect("select dither bg pass");
    let dit_ps = &bg_pkg.pixel_shaders[dit_pass.ps_index as usize];
    assert!(
        dit_ps
            .textures
            .iter()
            .any(|t| SysTexRole::from_name(&t.name) == Some(SysTexRole::Dither)),
        "expected g_SamplerDither on dither bg PS"
    );
    assert!(dxbc_ps_uses_discard(&dit_ps.bytecode));
    let _ = PASS_G_OPAQUE;
}
