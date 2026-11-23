use std::collections::HashSet;
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::assets::GameAssets;
use crate::assets::mdl::RawMdl;
use crate::assets::mtrl::MtrlFile;
use crate::assets::shpk::{PASS_G_OPAQUE, ShpkPackage};
use crate::assets::spm::build_shader_type_table;
use crate::db::load_estate;
use crate::scene::{InteriorOverrides, Scene, TableCustomOptions, resolve_mdl_material_path};

const GAME_DIR: &str = r"D:\SquareEnix\FINAL FANTASY XIV - A Realm Reborn\game";
const DB_PATH: &str = r"E:\FF14\Repos\PrivateTest\Foundation\world.db";

fn find_spm_bytes(assets: &mut GameAssets, file: &str) -> (String, Vec<u8>) {
    let full = format!("common/graphics/{file}");
    let bytes = assets
        .read_bytes(&full)
        .unwrap_or_else(|e| panic!("Could not read SPM {full}: {e}"));
    (full, bytes)
}

#[test]
fn spm_matches_retail_sha256() {
    let game = Path::new(GAME_DIR);
    assert!(game.exists(), "Missing retail game dir: {GAME_DIR}");
    let mut assets = GameAssets::open(game).expect("open GameAssets");

    let (p0, common) = find_spm_bytes(&mut assets, "common_shader_param.spm");
    let (p1, chara) = find_spm_bytes(&mut assets, "chara_shader_param.spm");
    let (p2, bg) = find_spm_bytes(&mut assets, "bg_shader_param.spm");
    println!("[test] SPM paths: {p0}, {p1}, {p2}");
    assert_eq!(
        format!("{:x}", Sha256::digest(&common)),
        "aeeb81fb268e95b5262724f06fef5e537abca52b0d93ebac3ba25b161ca55a5f"
    );
    assert_eq!(
        format!("{:x}", Sha256::digest(&chara)),
        "276f0fe2b98cd19981153b14d977940e6dc9b6ea386469ddd137b2f806a0cd6c"
    );
    assert_eq!(
        format!("{:x}", Sha256::digest(&bg)),
        "2a96b031e0c553a661642a6b4a6fd29308043041e2d5dc7092dbb4edbdd41325"
    );

    let table = build_shader_type_table(&common, &chara, &bg).expect("build SPM table");
    assert_eq!(table.len(), 32768);
    let hex = format!("{:x}", Sha256::digest(&table));
    assert_eq!(
        hex,
        "b532fa89d26493d63a70483066ce5aedacca742a027dc04c279a1899994b16c3"
    );
}

#[test]
fn shpk_selector_matches_known_nodes() {
    let game = Path::new(GAME_DIR);
    assert!(game.exists(), "Missing retail game dir: {GAME_DIR}");
    let mut assets = GameAssets::open(game).expect("open GameAssets");

    let bg_bytes = assets
        .read_bytes("shader/sm5/shpk/bg.shpk")
        .expect("read bg.shpk");
    let bg = ShpkPackage::parse("shader/sm5/shpk/bg.shpk", &bg_bytes).expect("parse bg.shpk");
    println!(
        "[test] bg.shpk: vs={}, ps={}, nodes={}, aliases={}",
        bg.vertex_shaders.len(),
        bg.pixel_shaders.len(),
        bg.nodes.len(),
        bg.alias_count
    );
    assert!(bg.nodes.len() > 9000);
    assert!(bg.alias_count > 350_000);

    let bgcc_bytes = assets
        .read_bytes("shader/sm5/shpk/bgcolorchange.shpk")
        .expect("read bgcolorchange.shpk");
    let bgcc = ShpkPackage::parse("shader/sm5/shpk/bgcolorchange.shpk", &bgcc_bytes)
        .expect("parse bgcolorchange.shpk");

    let table_mdl_path = "bgcommon/hou/indoor/general/0001/bgparts/fun_b0_m0001.mdl";
    let mdl_bytes = assets.read_bytes(table_mdl_path).expect("read table mdl");
    let mdl = RawMdl::parse(&mdl_bytes).expect("parse table mdl");
    assert!(!mdl.material_names.is_empty());

    let mtrl_path =
        resolve_mdl_material_path(&mut assets, table_mdl_path, &mdl.material_names[0]);
    let mtrl_bytes = assets.read_bytes(&mtrl_path).expect("read table mtrl");
    let mtrl = MtrlFile::parse(&mtrl_bytes).expect("parse table mtrl");
    println!(
        "[test] table mtrl={mtrl_path} shpk={} keys={:?}",
        mtrl.shpk_name, mtrl.shader_keys
    );
    assert_eq!(mtrl.shpk_name, "bgcolorchange.shpk");

    let pass = bgcc
        .select_main_pass(&mtrl.shader_keys)
        .expect("select main pass for fun_b0_m0001");
    assert_eq!(pass.pass_id, PASS_G_OPAQUE);
    assert_eq!(pass.vs_index, 5);
    assert_eq!(pass.ps_index, 3);
}

#[test]
fn estate_34000003_scene_resolution() {
    let game = Path::new(GAME_DIR);
    let db = Path::new(DB_PATH);
    assert!(game.exists(), "Missing retail game dir: {GAME_DIR}");
    assert!(db.exists(), "Missing world.db: {DB_PATH}");

    let estate = load_estate(db, 34_000_003).expect("load_estate");
    let (mut rot_min, mut rot_max) = (f32::INFINITY, f32::NEG_INFINITY);
    for f in &estate.furniture {
        rot_min = rot_min.min(f.rotation);
        rot_max = rot_max.max(f.rotation);
    }

    let mut assets = GameAssets::open(game).expect("open GameAssets");
    let scene = Scene::build_estate(
        &mut assets,
        Some(db),
        34_000_003,
        false,
        None,
        &InteriorOverrides::default(),
        0,
    )
    .expect("build estate 34000003 scene");

    assert_eq!(scene.territory_id, 1251);
    assert!(
        scene.draw_items.len() > 600,
        "draw_items len = {}",
        scene.draw_items.len()
    );
    assert!(!scene.point_lights.is_empty(), "expected point lights");

    let unique_mdls = scene.unique_mdl_paths();
    let mut unique_mtrls = HashSet::new();
    let mut custom_override_count = 0usize;
    let mut shpk_counts: std::collections::BTreeMap<String, usize> =
        std::collections::BTreeMap::new();

    for item in &scene.draw_items {
        if !item.material_overrides.is_empty() && item.is_furniture {
            custom_override_count += item.material_overrides.len();
        }
        let _meta = scene
            .mdl_meta(&item.mdl_path)
            .unwrap_or_else(|| panic!("missing mdl_meta for {}", item.mdl_path));
        let mdl_bytes = assets.read_bytes(&item.mdl_path).expect("read mdl");
        let mdl = RawMdl::parse(&mdl_bytes).expect("parse mdl");
        for mesh in &mdl.meshes {
            let mtrl_path = scene
                .resolved_material_path(item, mesh.material_index as usize)
                .unwrap_or_else(|| {
                    panic!(
                        "missing resolved material slot {} on {}",
                        mesh.material_index, item.mdl_path
                    )
                });
            assert!(
                !mtrl_path.is_empty(),
                "empty mtrl path on {} slot {}",
                item.mdl_path,
                mesh.material_index
            );
            if unique_mtrls.insert(mtrl_path.clone()) {
                let mtrl_bytes = assets
                    .read_bytes(&mtrl_path)
                    .unwrap_or_else(|e| panic!("unreadable mtrl {mtrl_path}: {e}"));
                let mtrl = MtrlFile::parse(&mtrl_bytes)
                    .unwrap_or_else(|e| panic!("failed parse mtrl {mtrl_path}: {e}"));
                *shpk_counts.entry(mtrl.shpk_name.clone()).or_insert(0) += 1;
            }
        }
    }

    println!(
        "[test] estate 34000003: draws={}, unique_mdls={}, unique_mtrls={}, lights={}, custom_furn_overrides={}, invisible_bg_parts={}, rot_range=[{:.3}, {:.3}]",
        scene.draw_items.len(),
        unique_mdls.len(),
        unique_mtrls.len(),
        scene.point_lights.len(),
        custom_override_count,
        scene.invisible_bg_parts,
        rot_min,
        rot_max
    );
    println!("[test] mtrl shpk distribution: {shpk_counts:?}");
    println!(
        "[test] bounds_min={:?}, bounds_max={:?}",
        scene.bounds_min, scene.bounds_max
    );
}

#[test]
fn shcd_parse_gtao_and_posteffect() {
    let dir = Path::new(GAME_DIR);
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
fn zone_env_h1i3_loads_cubemap_amb_envb() {
    use physis::lgb::Lgb;
    use physis::{Platform, ReadableFile};

    let dir = Path::new(GAME_DIR);
    if !dir.exists() {
        println!("Skipping: game dir missing");
        return;
    }
    let mut assets = GameAssets::open(dir).unwrap();
    let bg_name = assets
        .territory_bg
        .get(&1251)
        .expect("Territory 1251 should exist")
        .clone();
    let lgb_bytes = assets
        .read_bytes("bg/ffxiv/hou_xx/ind/h1i3/level/bg.lgb")
        .unwrap();
    let lgb = Lgb::from_existing(Platform::Win32, &lgb_bytes).expect("parse bg.lgb");
    let env = crate::assets::env::load_zone_environment(&mut assets, &bg_name, &lgb);
    println!("[test] loaded env: {:?}", env);

    assert_eq!(
        env.envb_path.as_deref(),
        Some("bgcommon/env/global/ffxiv_genv/genv_hou_xx/genv_h1i0.envb")
    );
    let amb_path = env.amb_path.as_deref().expect("h1i3 should resolve amb_path");
    let env_map_path = env
        .env_map_path
        .as_deref()
        .expect("h1i3 should resolve env_map_path");
    assert!(amb_path.contains("evl10854176.amb"), "amb_path={amb_path}");
    assert!(
        env_map_path.contains("evl10854176.tex"),
        "env_map_path={env_map_path}"
    );
    assert!(
        (env.ambient_sh_r[3] - 0.3636).abs() < 0.02,
        "unexpected R.L0={}",
        env.ambient_sh_r[3]
    );

    let tex_bytes = assets.read_bytes(env_map_path).unwrap();
    let tex = physis::tex::Texture::from_existing(Platform::Win32, &tex_bytes)
        .expect("cubemap tex parse");
    assert_eq!(tex.width, 256);
    assert_eq!(tex.height, 256);
    assert_eq!(tex.mip_levels, 9);
    assert_eq!(tex.layers(), 6);

    let atten_bytes = assets
        .read_bytes("common/graphics/texture/-attenuation.tex")
        .unwrap();
    let atten = physis::tex::Texture::from_existing(Platform::Win32, &atten_bytes)
        .expect("attenuation tex parse");
    assert_eq!(atten.width, 256);
    assert_eq!(atten.height, 1);
}

#[test]
fn shcd_parse_r4_temporal_and_high_gtao() {
    let dir = Path::new(GAME_DIR);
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
                assert!(clip.w > 0.0, "face {k} dir {dir:?} behind camera: w={}", clip.w);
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
fn envb_eorzea_time_and_light_level_table() {
    let scales: Vec<f32> = (0..=5).map(crate::renderer::light_level_scale).collect();
    assert_eq!(scales, vec![1.0, 0.8, 0.6, 0.4, 0.2, 0.0]);

    let dir = Path::new(GAME_DIR);
    let db = Path::new(DB_PATH);
    if !dir.exists() || !db.exists() {
        println!("Skipping scene half: game/db missing");
        return;
    }
    let mut assets = GameAssets::open(dir).unwrap();
    let scene = Scene::build_estate(
        &mut assets,
        Some(db),
        34_000_003,
        false,
        None,
        &InteriorOverrides::default(),
        0,
    )
    .unwrap();

    let chand_draws = scene.draw_items.iter().filter(|d| d.is_chandelier).count();
    let chand_lights = scene.point_lights.iter().filter(|l| l.is_chandelier).count();
    assert!(chand_draws > 0, "expected chandelier draws in estate 34000003");
    assert!(chand_lights > 0, "expected chandelier lights in estate 34000003");

    let noon = scene.env.evaluate(12.0);
    let night = scene.env.evaluate(0.0);
    assert!(noon.sun_dir.is_finite() && noon.sun_dir.y > 0.2);
    assert!(night.sun_dir.is_finite() && night.sun_dir.y > 0.2);
    assert!(noon.key_light_intensity.is_finite());
    assert!(night.key_light_intensity.is_finite());
}

#[test]
fn shcd_parse_r5_eye_adaptation() {
    let dir = Path::new(GAME_DIR);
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
fn avfx_parse_estate_34000003() {
    let dir = Path::new(GAME_DIR);
    let db = Path::new(DB_PATH);
    if !dir.exists() || !db.exists() {
        println!("Skipping test: game/db missing");
        return;
    }
    let mut assets = GameAssets::open(dir).unwrap();
    let scene = Scene::build_estate(
        &mut assets,
        Some(db),
        34_000_003,
        false,
        None,
        &InteriorOverrides::default(),
        0,
    )
    .unwrap();

    assert!(
        scene.vfx_instances.len() >= 40,
        "expected >= 40 vfx instances in estate 34000003, got {}",
        scene.vfx_instances.len()
    );
    let mut unique = HashSet::new();
    let mut non_empty_parsed = 0usize;
    for inst in &scene.vfx_instances {
        if unique.insert(inst.asset_path.clone()) {
            let bytes = assets.read_bytes(&inst.asset_path).unwrap();
            let parsed = crate::assets::avfx::parse_avfx(&bytes);
            if !parsed.particles.is_empty() {
                non_empty_parsed += 1;
            }
        }
    }
    assert!(
        non_empty_parsed > 0,
        "expected parsed .avfx particles across {} unique VFX files",
        unique.len()
    );

    let gobo_planes = scene
        .point_lights
        .iter()
        .filter(|l| l.shape == crate::scene::SceneLightShape::Flat && l.texture_path.is_some())
        .count();
    assert!(
        gobo_planes > 0,
        "expected gobo-textured Flat lights in estate 34000003"
    );
}

#[test]
fn envb_r5_extra_ambient_daylight_curve() {
    let dir = Path::new(GAME_DIR);
    if !dir.exists() {
        println!("Skipping test: game dir not present");
        return;
    }
    let mut assets = GameAssets::open(dir).unwrap();
    let bytes = assets
        .read_bytes("bgcommon/env/global/ffxiv_genv/genv_hou_xx/genv_h1i0.envb")
        .unwrap();
    use physis::ReadableFile;
    let envb = physis::envb::Envb::from_existing(physis::Platform::Win32, &bytes).unwrap();
    let mut env = crate::assets::env::ZoneEnvironment::default();
    crate::assets::env::apply_envb(&envb, &mut env);

    let noon = env.evaluate(12.0);
    let midnight = env.evaluate(0.0);
    assert!(
        noon.daylight_factor > 0.8,
        "expected noon daylight_factor > 0.8, got {}",
        noon.daylight_factor
    );
    assert!(
        midnight.daylight_factor < 0.1,
        "expected midnight daylight_factor < 0.1, got {}",
        midnight.daylight_factor
    );
}

#[test]
fn avfx_r6_modl_and_uvscroll_parse() {
    let dir = Path::new(GAME_DIR);
    if !dir.exists() {
        println!("Skipping test: game dir not present");
        return;
    }
    let mut assets = GameAssets::open(dir).unwrap();
    let bytes = assets
        .read_bytes("bgcommon/hou/common/vfx_hou_ind1/eff/igene_0698_u.avfx")
        .unwrap();
    let parsed = crate::assets::avfx::parse_avfx(&bytes);
    assert!(
        !parsed.models.is_empty(),
        "expected embedded 3D Modl geometry in igene_0698_u.avfx"
    );
    assert!(
        parsed
            .models
            .iter()
            .all(|m| !m.vertices.is_empty() && !m.indices.is_empty() && m.indices.len() % 3 == 0),
        "expected valid non-empty triangle indices in Modl"
    );
    let has_uv_or_model_particle = parsed.particles.iter().any(|p| {
        matches!(p.kind, crate::assets::avfx::AvfxParticleKind::Model { .. })
            || !p.uv_sets.is_empty()
    });
    assert!(
        has_uv_or_model_particle,
        "expected Model particle or UvSt curve in igene_0698_u.avfx"
    );

    let fire_bytes = assets
        .read_bytes("bgcommon/hou/common/vfx_hou_ind1/eff/i_fire101_2y.avfx")
        .unwrap();
    let fire = crate::assets::avfx::parse_avfx(&fire_bytes);
    assert!(
        (fire.revised_scale[0] - 0.3).abs() < 1e-4,
        "expected RvSx ~ 0.3 in i_fire101_2y.avfx, got {:?}",
        fire.revised_scale
    );
    assert!(
        fire.particles
            .iter()
            .any(|p| matches!(p.kind, crate::assets::avfx::AvfxParticleKind::Model { .. })),
        "expected Modl flame particle in i_fire101_2y.avfx"
    );
}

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
fn avfx_r7_holodisplay_emits_and_rmt() {
    let dir = Path::new(GAME_DIR);
    if !dir.exists() {
        println!("Skipping test: game dir not present");
        return;
    }
    let mut assets = GameAssets::open(dir).unwrap();
    let scene = Scene::build_table_only(&mut assets, Some(1534), 0, &TableCustomOptions::default())
        .expect("build Holodisplay (cat=1534) scene");
    let holo_inst = scene
        .vfx_instances
        .iter()
        .find(|v| v.asset_path.contains("igene1397b_y.avfx"))
        .expect("expected igene1397b_y.avfx on Holodisplay (cat=1534)");

    let bytes = assets.read_bytes(&holo_inst.asset_path).unwrap();
    let parsed = crate::assets::avfx::parse_avfx(&bytes);

    assert!(
        parsed.particles.len() >= 20,
        "expected >= 20 particles in igene1397b_y.avfx, got {}",
        parsed.particles.len()
    );
    assert!(
        parsed
            .particles
            .iter()
            .any(|p| p.blend_mode == 10 && p.additive && p.brightness >= 5.0),
        "expected RMT==10 additive particle with brightness >= 5.0"
    );
    assert!(
        parsed
            .particles
            .iter()
            .any(|p| (p.emit_rot[0] + 1.46).abs() < 0.1),
        "expected Emit[9] emit_rot[0] near -1.46 rad"
    );
    assert!(
        parsed
            .particles
            .iter()
            .any(|p| p.tc1.wrap_u == 2 && p.tc1.wrap_v == 2),
        "expected TBUT/TBVT MIRROR wrap_u==2, wrap_v==2 on hologram frame particle"
    );
}

#[test]
fn avfx_r8_holodisplay_emit9_loop_scale_and_dpof() {
    let dir = Path::new(GAME_DIR);
    if !dir.exists() {
        println!("Skipping test: game dir not present");
        return;
    }
    let mut assets = GameAssets::open(dir).unwrap();
    let bytes = assets
        .read_bytes("bgcommon/hou/common/vfx_hou_ind1/eff/igene1397b_y.avfx")
        .unwrap();
    let parsed = crate::assets::avfx::parse_avfx(&bytes);

    let kbd = parsed
        .particles
        .iter()
        .find(|p| {
            p.texture_path.contains("i1397_b_y.atex")
                && matches!(
                    p.kind,
                    crate::assets::avfx::AvfxParticleKind::Model {
                        model_index: 8,
                        ..
                    }
                )
        })
        .expect("expected keyboard graphic particle Ptcl[19] (Modl[8], i1397_b_y.atex)");
    assert!(
        kbd.emit_scale[1] > 0.95 && kbd.emit_scale[1] <= 1.05,
        "expected Emit[9] steady-state loop emit_scale[1] ~ 1.0, got {}",
        kbd.emit_scale[1]
    );
    assert!(
        (kbd.depth_offset - 0.01).abs() < 1e-4,
        "expected DpOf ~ 0.01 on keyboard Ptcl[19], got {}",
        kbd.depth_offset
    );

    let bg_plate = parsed
        .particles
        .iter()
        .find(|p| {
            p.texture_path.contains("cybr008_y_bc1.atex")
                && !p.additive
                && matches!(
                    p.kind,
                    crate::assets::avfx::AvfxParticleKind::Model {
                        model_index: 9,
                        ..
                    }
                )
        })
        .expect("expected alpha background plate Ptcl[22] on Modl[9]");
    assert!(
        bg_plate.depth_offset.abs() < 1e-5,
        "expected DpOf == 0.0 on background plate, got {}",
        bg_plate.depth_offset
    );
}

#[test]
fn faerie_door_light_range_rate_and_cone() {
    let dir = Path::new(GAME_DIR);
    let db = Path::new(DB_PATH);
    if !dir.exists() || !db.exists() {
        println!("Skipping test: game/db missing");
        return;
    }
    let mut assets = GameAssets::open(dir).unwrap();
    let scene = Scene::build_estate(
        &mut assets,
        Some(db),
        34_000_003,
        false,
        None,
        &InteriorOverrides::default(),
        0,
    )
    .unwrap();

    let faerie = scene
        .point_lights
        .iter()
        .find(|l| {
            l.shape == crate::scene::SceneLightShape::Spot && (l.range_rate - 300.0).abs() < 1.0
        })
        .expect("expected RangeRate=300 spot light (faerie door) in estate 34000003");
    assert!(
        faerie.effective_range <= 1.2,
        "expected RangeRate=300 effective_range <= 1.2m, got {}",
        faerie.effective_range
    );
    assert!(
        faerie.attenuation_scale < 0.01,
        "expected attenuation_scale < 0.01 for RangeRate=300, got {}",
        faerie.attenuation_scale
    );
    assert!(
        faerie.spot_cone_falloff_deg > 7.0,
        "expected spot_cone_falloff_deg > 7.0 on faerie door light, got {}",
        faerie.spot_cone_falloff_deg
    );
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
fn dxbc_discard_scanner_matches_retail_shaders() {
    let dir = Path::new(GAME_DIR);
    if !dir.exists() {
        println!("Skipping test: game dir not present");
        return;
    }
    let mut assets = GameAssets::open(dir).unwrap();
    let bg_bytes = assets.read_bytes("shader/sm5/shpk/bg.shpk").unwrap();
    let bg = ShpkPackage::parse("shader/sm5/shpk/bg.shpk", &bg_bytes).unwrap();
    let bgcc_bytes = assets
        .read_bytes("shader/sm5/shpk/bgcolorchange.shpk")
        .unwrap();
    let bgcc = ShpkPackage::parse("shader/sm5/shpk/bgcolorchange.shpk", &bgcc_bytes).unwrap();

    assert!(
        !crate::renderer::dxbc_ps_uses_discard(&bg.pixel_shaders[0].bytecode),
        "bg.shpk PS[0] should not use discard"
    );
    assert!(
        !crate::renderer::dxbc_ps_uses_discard(&bgcc.pixel_shaders[3].bytecode),
        "bgcolorchange.shpk PS[3] should not use discard"
    );
    assert!(
        crate::renderer::dxbc_ps_uses_discard(&bgcc.pixel_shaders[5].bytecode),
        "bgcolorchange.shpk PS[5] should use discard"
    );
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
fn r9_local_light_intensity_sq_and_range() {
    use crate::scene::{LightFalloffType, SceneLightShape};

    let game = Path::new(GAME_DIR);
    let db = Path::new(DB_PATH);
    if !game.exists() || !db.exists() {
        println!("Skipping: game dir or world.db missing");
        return;
    }
    let mut assets = GameAssets::open(game).expect("open GameAssets");
    let scene = Scene::build_estate(
        &mut assets,
        Some(db),
        34_000_003,
        false,
        None,
        &InteriorOverrides::default(),
        0,
    )
    .expect("build estate 34000003 scene");

    let chandelier = scene
        .point_lights
        .iter()
        .find(|l| {
            l.is_chandelier
                && l.shape == SceneLightShape::Point
                && (l.intensity - 4.0).abs() < 1e-3
        })
        .expect("expected I=4.0 chandelier point light in estate 34000003");
    let max_c = chandelier.color_linear[0]
        .max(chandelier.color_linear[1])
        .max(chandelier.color_linear[2]);
    assert!(
        (max_c - 16.0).abs() < 0.25,
        "chandelier intensity^2 expected ~16.0, got {max_c} ({:?})",
        chandelier.color_linear
    );
    assert_eq!(chandelier.falloff_type, LightFalloffType::Quadratic);
    assert!((chandelier.range_rate - 1.0).abs() < 1e-4);
    assert!((chandelier.attenuation_scale - 1.0).abs() < 1e-4);
    assert!(
        (chandelier.effective_range - 28.56).abs() < 0.5,
        "chandelier effective_range={}",
        chandelier.effective_range
    );
    assert!(
        chandelier.ssao_omnishadows,
        "lmp_s0_m0056.sgb light should decode SSAO_Omnishadows=1 from +0x55"
    );

    let window_flat = scene
        .point_lights
        .iter()
        .find(|l| l.shape == SceneLightShape::Flat && l.follows_directional_light)
        .expect("expected TimeAdjusted window Flat light in estate 34000003");
    let wf_max = window_flat.color_linear[0]
        .max(window_flat.color_linear[1])
        .max(window_flat.color_linear[2]);
    assert!(
        (wf_max - 100.0).abs() < 1.0,
        "window flat I=10.0 squared max_c expected ~100.0, got {wf_max}"
    );
    assert_eq!(window_flat.falloff_type, LightFalloffType::Cubic);
    assert!((window_flat.range_rate - 2.0).abs() < 1e-4);
    assert!(window_flat.follows_directional_light);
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
        from_furniture: false,
        owner_furniture_id: None,
        is_chandelier: false,
        base_visible: true,
        base_light_active: true,
        visible: true,
        anim_seed: 0,
        anim_chain: Vec::new(),
        texture_path: None,
        follows_directional_light: true,
        ssao_omnishadows: false,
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
    assert!((rows[5][2] - 13.66).abs() < 1e-4);
    assert!((rows[5][3] - 1.0).abs() < 1e-4);
    // Must not double-multiply by light.intensity; applies dir_light * incidence_cos cleanly
    let expected_diff = 100.0 * 0.25 * incidence_cos;
    assert!((rows[2][0] - expected_diff).abs() < 1e-3);

    // Opposite-facing window receives zero incidence
    eval_env.sun_dir = Vec3::new(0.0, 0.5, 1.0).normalize();
    let (_, _, opp_cos, _) = compute_plane_skew(&light, &eval_env);
    assert_eq!(opp_cos, 0.0);
}

#[test]
fn r9_ambient_sh_norm_and_light_level() {
    use crate::renderer::{
        env_light_level_scale, light_level_scale, pack_ambient_param_array, sky_visibility_scale,
    };
    use glam::{Mat4, Vec3};
    use physis::lgb::Lgb;
    use physis::{Platform, ReadableFile};

    assert!((env_light_level_scale(5) - 0.1).abs() < 1e-6);
    assert!((env_light_level_scale(0) - 1.0).abs() < 1e-6);
    assert!((sky_visibility_scale(5) - 0.01).abs() < 1e-6);
    assert!((sky_visibility_scale(0) - 1.0).abs() < 1e-6);

    let dir = Path::new(GAME_DIR);
    if !dir.exists() {
        println!("Skipping: game dir missing");
        return;
    }
    let mut assets = GameAssets::open(dir).unwrap();
    let bg_name = assets.territory_bg.get(&1251).unwrap().clone();
    let lgb_bytes = assets
        .read_bytes("bg/ffxiv/hou_xx/ind/h1i3/level/bg.lgb")
        .unwrap();
    let lgb = Lgb::from_existing(Platform::Win32, &lgb_bytes).unwrap();
    let env = crate::assets::env::load_zone_environment(&mut assets, &bg_name, &lgb);
    assert!(
        env.ambient_sh_r[1] < 0.0,
        "evl10854176.amb R.l1_y should preserve retail negative value without flip"
    );

    let night = env.evaluate(0.0);
    let noon = env.evaluate(12.0);
    assert!(
        (night.extra_ambient_intensity - 0.48).abs() < 1e-3,
        "night extra_ambient_intensity={}",
        night.extra_ambient_intensity
    );
    assert!(
        (night.extra_ambient_rgb[0] - 1.0).abs() < 1e-3,
        "night extra_ambient_rgb={:?}",
        night.extra_ambient_rgb
    );
    assert!(
        night.dir_light_color_sq[0] < 0.01,
        "night dir_light_color_sq={:?}",
        night.dir_light_color_sq
    );
    assert!(
        (noon.extra_ambient_intensity - 0.48).abs() < 1e-3,
        "noon extra_ambient_intensity={}",
        noon.extra_ambient_intensity
    );
    assert!(
        (noon.key_light_intensity - 1.4).abs() < 0.05,
        "noon key_light_intensity={}",
        noon.key_light_intensity
    );
    let amb_bytes =
        pack_ambient_param_array(&env, &night, Mat4::IDENTITY, light_level_scale(5), true);
    let prefix: &[[f32; 4]] = bytemuck::cast_slice(&amb_bytes[..256]);
    assert!((prefix[8][0] - 0.002).abs() < 1e-6);
    assert!((prefix[8][1] - 1.10).abs() < 1e-5);
    assert!((prefix[8][2] - 0.01).abs() < 1e-6);
    assert!(
        prefix[9][2].abs() < 1e-6,
        "indoor housing bakeLightRate (cb2[base+5].z) must be 0.0, got {}",
        prefix[9][2]
    );

    let norm_r = prefix[4][3].abs() + Vec3::new(prefix[4][0], prefix[4][1], prefix[4][2]).length();
    assert!(norm_r <= 1.0001, "normalized R SH L1+L0={norm_r}");
    assert!(prefix[7][3] >= 1.0);

    // Retail indoor housing uses EnvSimulator fixed ambient (`extra_ambient_rgb * extra_int^2 * env_level`)
    // directly with NO ambient_scale^2 multiplier.
    assert!(env.is_indoor_housing);
    let l0_for = |ll: u8| -> f32 {
        let bytes =
            pack_ambient_param_array(&env, &night, Mat4::IDENTITY, light_level_scale(ll), true);
        let p: &[[f32; 4]] = bytemuck::cast_slice(&bytes[..256]);
        p[4][3] * p[7][3]
    };
    let expected_lv2_r =
        night.extra_ambient_rgb[0] * night.extra_ambient_intensity.powi(2) * env_light_level_scale(2);
    assert!(
        (l0_for(2) - expected_lv2_r).abs() < 1e-4,
        "lv2 indoor R L0 mismatch: {} vs {expected_lv2_r}",
        l0_for(2)
    );
    assert!(
        (l0_for(2) - 0.147_456).abs() < 1e-3,
        "lv2 indoor R L0 expected ~0.147456, got {}",
        l0_for(2)
    );
    assert!(l0_for(0) > l0_for(1) && l0_for(1) > l0_for(2) && l0_for(2) > l0_for(4) && l0_for(4) > l0_for(5));
}

#[test]
fn r9_tonemap_lut_1024_and_envb_params() {
    use physis::lgb::Lgb;
    use physis::{Platform, ReadableFile};

    let dir = Path::new(GAME_DIR);
    if !dir.exists() {
        println!("Skipping: game dir missing");
        return;
    }
    let mut assets = GameAssets::open(dir).unwrap();
    let bg_name = assets.territory_bg.get(&1251).unwrap().clone();
    let lgb_bytes = assets
        .read_bytes("bg/ffxiv/hou_xx/ind/h1i3/level/bg.lgb")
        .unwrap();
    let lgb = Lgb::from_existing(Platform::Win32, &lgb_bytes).unwrap();
    let env = crate::assets::env::load_zone_environment(&mut assets, &bg_name, &lgb);
    let noon = env.evaluate(12.0);

    assert!((noon.tonemap_blend - 0.10).abs() < 1e-4);
    assert!((noon.tonemap_curve_blend - 0.95).abs() < 1e-4);
    assert!((noon.tonemap_key_lum - 0.30).abs() < 1e-4);
    assert!((noon.tonemap_min_exp - 1.0).abs() < 1e-4);
    assert!((noon.tonemap_max_exp - 3.0).abs() < 1e-4);
    assert!((noon.tonemap_adapt_rate - 2.0).abs() < 1e-4);
    assert_eq!(noon.fake_specular_count, 3);
    assert!((noon.fake_specular_colors[0][0] - ((229.0f32 / 255.0) * 0.05).powi(2)).abs() < 1e-5);
    assert!((noon.fake_specular_colors[0][1] - ((242.0f32 / 255.0) * 0.05).powi(2)).abs() < 1e-5);
    assert!((noon.fake_specular_colors[0][2] - ((255.0f32 / 255.0) * 0.05).powi(2)).abs() < 1e-5);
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

    let dir = Path::new(GAME_DIR);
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
#[expect(clippy::too_many_lines, reason = "remediation: split the timeline cases when moving the SGB tests to their domain module")]
fn r10_sgb_timeline_default_state() {
    use crate::scene::sgb_timeline::{evaluate_sgb_initial_state, extract_shared_group_overrides};

    // Build minimal synthetic SGB1 + SCN1 with two timelines:
    //   - TL0 (auto_play=true, loop=false): C019 @ t=0 sets inst 10 visible=true, C019 @ t=29 tries visible=false (must ignore!)
    //   - TL1 (sub_id=1, auto_play=false, state_mode=3, on_sub_id=1): C109 light=off (inst 11), C110 emissive_off (inst 12), C059 vfx=true (inst 13)
    fn push_u32(v: &mut Vec<u8>, x: u32) {
        v.extend_from_slice(&x.to_le_bytes());
    }
    fn push_i32(v: &mut Vec<u8>, x: i32) {
        v.extend_from_slice(&x.to_le_bytes());
    }
    fn push_u16(v: &mut Vec<u8>, x: u16) {
        v.extend_from_slice(&x.to_le_bytes());
    }

    let mut sgb = vec![0u8; 0x100];
    sgb[0..4].copy_from_slice(b"SGB1");
    let scn = 12usize;
    sgb[scn..scn + 4].copy_from_slice(b"SCN1");
    // scn + 8 = 20. Put TimelineSection at 0x60 (rel +0x4C from 20) and Action at 0x70 (rel +0x5C from 20).
    let tl_sec = 0x60usize;
    let act = 0x70usize;
    sgb[scn + 0x18..scn + 0x1C].copy_from_slice(&((tl_sec as i32) - (scn as i32 + 8)).to_le_bytes());
    sgb[scn + 0x28..scn + 0x2C].copy_from_slice(&((act as i32) - (scn as i32 + 8)).to_le_bytes());

    // Action header: state_mode=3 (+24), on_sub_id=1 (+1), default_sub_id=2 (+5)
    sgb[act + 1] = 1;
    sgb[act + 5] = 2;
    sgb[act + 24..act + 28].copy_from_slice(&3i32.to_le_bytes());

    // TimelineSection: offset to array at tl_arr, count = 2
    sgb.resize(0x200, 0);
    let tl_arr = 0x90usize;
    sgb[tl_sec..tl_sec + 4].copy_from_slice(&((tl_arr - tl_sec) as i32).to_le_bytes());
    sgb[tl_sec + 4..tl_sec + 8].copy_from_slice(&2i32.to_le_bytes());

    // Helper to append a TMLB block and return its byte offset
    type TmlbEv<'a> = (&'a [u8; 4], u16, u32);
    let append_tmlb = |buf: &mut Vec<u8>, items: &[(u32, &[TmlbEv<'_>])]| -> usize {
        let tmb_p = buf.len();
        buf.extend_from_slice(b"TMLB");
        push_u32(buf, 0);
        let node_cnt = items.iter().map(|(_, evs)| 2 + evs.len()).sum::<usize>() as u32;
        push_u32(buf, node_cnt);

        let mut next_id = 1u16;
        for (i, (_, evs)) in items.iter().enumerate() {
            let tmac_time = i as u16;
            let tr_id = next_id;
            next_id += 1;
            let mut c_ids = Vec::new();
            for _ in *evs {
                c_ids.push(next_id);
                next_id += 1;
            }
            // TMAC: 28B header + 2B list
            let p = buf.len();
            buf.extend_from_slice(b"TMAC");
            push_u32(buf, 32);
            push_u16(buf, 0);
            push_u16(buf, tmac_time);
            push_u32(buf, 0);
            push_u32(buf, 0);
            push_i32(buf, 28 - 8); // loff relative to p+8
            push_i32(buf, 1);
            push_u16(buf, tr_id);
            push_u16(buf, 0);
            assert_eq!(buf.len() - p, 32);

            // TMTR: 24B header + 2B*N (aligned to 4)
            let tr_p = buf.len();
            buf.extend_from_slice(b"TMTR");
            let pad = (c_ids.len() * 2 + 3) & !3;
            push_u32(buf, (24 + pad) as u32);
            push_u16(buf, tr_id);
            push_u16(buf, 0);
            push_i32(buf, 24 - 8);
            push_i32(buf, c_ids.len() as i32);
            push_u32(buf, 0);
            for &cid in &c_ids {
                push_u16(buf, cid);
            }
            if c_ids.len() % 2 == 1 {
                push_u16(buf, 0);
            }
            assert_eq!(buf.len() - tr_p, 24 + pad);

            for (idx, &(tag, ctime, arg2)) in evs.iter().enumerate() {
                buf.extend_from_slice(tag);
                push_u32(buf, 24);
                push_u16(buf, c_ids[idx]);
                push_u16(buf, ctime);
                push_u32(buf, 0);
                push_u32(buf, 0);
                push_u32(buf, arg2);
            }
        }
        tmb_p
    };

    // TL0 @ tl_arr + 0 (auto_play=true)
    let tp0 = tl_arr;
    let inst0 = sgb.len();
    for i in 0..6u32 {
        push_i32(&mut sgb, i as i32);
        push_u32(&mut sgb, 10 + i);
    }
    let tmb0 = append_tmlb(
        &mut sgb,
        &[
            (0, &[(b"C019", 0, 257), (b"C019", 29, 256)]), // inst 10 visible=true; t=29 ignored
            (1, &[(b"C109", 0, 0)]),                      // inst 11 light_active=false
            (2, &[(b"C110", 0, 0)]),                      // inst 12 emissive_off
            (3, &[(b"C058", 0, 0)]),                      // inst 13 vfx_active=true
            (4, &[(b"C059", 0, 1)]),                      // inst 14 vfx_active=false
            (5, &[(b"C140", 0, 10.0f32.to_bits())]),      // inst 15 vfx_active=false
        ],
    );
    sgb[tp0..tp0 + 4].copy_from_slice(&0u32.to_le_bytes()); // sub_id = 0
    sgb[tp0 + 8..tp0 + 12].copy_from_slice(&((inst0 - tp0) as i32).to_le_bytes());
    sgb[tp0 + 12..tp0 + 16].copy_from_slice(&6i32.to_le_bytes());
    sgb[tp0 + 20..tp0 + 24].copy_from_slice(&((tmb0 - tp0) as i32).to_le_bytes());
    sgb[tp0 + 0x20] = 1; // auto_play = true

    // TL1 @ tl_arr + 0x2C (auto_play=false -> interaction toggle, MUST NOT run on load)
    let tp1 = tl_arr + 0x2C;
    let inst1 = sgb.len();
    for i in 0..3u32 {
        push_i32(&mut sgb, i as i32);
        push_u32(&mut sgb, 16 + i);
    }
    let tmb1 = append_tmlb(
        &mut sgb,
        &[
            (0, &[(b"C019", 0, 256)]), // inst 16
            (1, &[(b"C109", 0, 1)]),   // inst 17
            (2, &[(b"C058", 0, 0)]),   // inst 18
        ],
    );
    sgb[tp1..tp1 + 4].copy_from_slice(&1u32.to_le_bytes()); // sub_id = 1 == on_sub_id
    sgb[tp1 + 8..tp1 + 12].copy_from_slice(&((inst1 - tp1) as i32).to_le_bytes());
    sgb[tp1 + 12..tp1 + 16].copy_from_slice(&3i32.to_le_bytes());
    sgb[tp1 + 20..tp1 + 24].copy_from_slice(&((tmb1 - tp1) as i32).to_le_bytes());

    let st = evaluate_sgb_initial_state(&sgb);
    assert_eq!(st.visibility.get(&10), Some(&true), "t=29 C019 must not clobber t=0");
    assert_eq!(st.light_active.get(&11), Some(&false));
    assert!(st.emissive_off.contains(&12));
    assert_eq!(st.vfx_active.get(&13), Some(&true));
    assert_eq!(st.vfx_active.get(&14), Some(&false));
    assert_eq!(st.vfx_active.get(&15), Some(&false));
    assert!(!st.visibility.contains_key(&16), "non-AutoPlay toggle timeline must not execute");
    assert!(!st.light_active.contains_key(&17), "non-AutoPlay toggle timeline must not execute");
    assert!(!st.vfx_active.contains_key(&18), "non-AutoPlay toggle timeline must not execute");

    // Verify extract_shared_group_overrides guards 12-byte vs 48-byte records
    let mut lgb = vec![0u8; 0x300];
    lgb[0..4].copy_from_slice(b"LGB1");
    let lgp = 12usize;
    lgb[lgp..lgp + 4].copy_from_slice(b"LGP1");
    let layer_off = 0x40usize;
    let chunk_end = 0x300i32;
    lgb[lgp + 4..lgp + 8].copy_from_slice(&(chunk_end - lgp as i32).to_le_bytes());
    let arr_off = lgp + 24;
    lgb[lgp + 20..lgp + 24].copy_from_slice(&1i32.to_le_bytes());
    lgb[arr_off..arr_off + 4].copy_from_slice(&((layer_off - arr_off) as i32).to_le_bytes());

    let obj_tbl = 0x80usize;
    lgb[layer_off + 8..layer_off + 12].copy_from_slice(&((obj_tbl - layer_off) as i32).to_le_bytes());
    lgb[layer_off + 12..layer_off + 16].copy_from_slice(&2i32.to_le_bytes());

    let obj0 = 0xA0usize;
    let obj1 = 0x160usize;
    lgb[obj_tbl..obj_tbl + 4].copy_from_slice(&((obj0 - obj_tbl) as i32).to_le_bytes());
    lgb[obj_tbl + 4..obj_tbl + 8].copy_from_slice(&((obj1 - obj_tbl) as i32).to_le_bytes());

    // obj0: type=6 (SharedGroup), sg_id=100, 12-byte override member 7 flags=0x04 -> false
    lgb[obj0..obj0 + 4].copy_from_slice(&6i32.to_le_bytes());
    lgb[obj0 + 4..obj0 + 8].copy_from_slice(&100u32.to_le_bytes());
    let sg0 = obj0 + 0x30;
    let ov0 = 0x60i32;
    let mp0 = ov0 + 12;
    lgb[sg0 + 0x08..sg0 + 0x0C].copy_from_slice(&ov0.to_le_bytes());
    lgb[sg0 + 0x0C..sg0 + 0x10].copy_from_slice(&1i32.to_le_bytes());
    lgb[sg0 + 0x1C..sg0 + 0x20].copy_from_slice(&mp0.to_le_bytes());
    let rec0 = sg0 + ov0 as usize;
    lgb[rec0..rec0 + 4].copy_from_slice(&7u32.to_le_bytes());
    lgb[rec0 + 4..rec0 + 8].copy_from_slice(&0x04u32.to_le_bytes());

    // obj1: type=6 (SharedGroup), sg_id=200, 48-byte SGOverriddenLight block -> MUST BE SKIPPED!
    lgb[obj1..obj1 + 4].copy_from_slice(&6i32.to_le_bytes());
    lgb[obj1 + 4..obj1 + 8].copy_from_slice(&200u32.to_le_bytes());
    let sg1 = obj1 + 0x30;
    let ov1 = 0x60i32;
    let mp1 = ov1 + 48;
    lgb[sg1 + 0x08..sg1 + 0x0C].copy_from_slice(&ov1.to_le_bytes());
    lgb[sg1 + 0x0C..sg1 + 0x10].copy_from_slice(&1i32.to_le_bytes());
    lgb[sg1 + 0x1C..sg1 + 0x20].copy_from_slice(&mp1.to_le_bytes());
    let rec1 = sg1 + ov1 as usize;
    lgb[rec1..rec1 + 4].copy_from_slice(&9u32.to_le_bytes());
    lgb[rec1 + 4..rec1 + 8].copy_from_slice(&0x04u32.to_le_bytes());

    let ovs = extract_shared_group_overrides(&lgb);
    assert_eq!(ovs.get(&100).and_then(|m| m.get(&7)), Some(&false));
    assert!(!ovs.contains_key(&200));

    if let Ok(mut assets) = crate::assets::GameAssets::open(std::path::Path::new(
        r"D:\SquareEnix\FINAL FANTASY XIV - A Realm Reborn\game",
    )) {
        if let Some(real_lgb) = assets.try_read_bytes("bg/ffxiv/hou_xx/ind/h1i3/level/bg.lgb") {
            let _real_ovs = extract_shared_group_overrides(&real_lgb);
        }
        if let Some(holo_sgb) =
            assets.try_read_bytes("bgcommon/hou/indoor/general/1397/asset/fun_b0_m1397.sgb")
        {
            let holo_st = evaluate_sgb_initial_state(&holo_sgb);
            assert_eq!(holo_st.vfx_active.get(&11), Some(&true));
            assert!(!holo_st.emissive_off.contains(&1));
        }
    }
}

#[test]
fn r10_bgpart_flags_and_housing_ssao() {
    let f_off = crate::renderer::encode_instance_sky_vis(0.75, true, false);
    let f_on = crate::renderer::encode_instance_sky_vis(0.75, true, true);
    assert!((f_off.abs() - 0.75).abs() < 1e-6);
    assert_eq!(f_off, -f_on);

    let bg_off = crate::renderer::encode_instance_sky_vis(0.75, false, false);
    let bg_on = crate::renderer::encode_instance_sky_vis(0.75, false, true);
    assert_eq!(bg_off, bg_on);

    if let Ok(mut assets) = crate::assets::GameAssets::open(std::path::Path::new(
        r"D:\SquareEnix\FINAL FANTASY XIV - A Realm Reborn\game",
    )) && let Some(lgb_bytes) = assets.try_read_bytes("bg/ffxiv/hou_xx/ind/h1i3/level/bg.lgb")
    {
        // Extract real housing .mdl strings embedded in h1i3 bg.lgb and inspect flags1 & clip dist
        let mut checked = 0usize;
        let mut idx = 0usize;
        while let Some(rel) = lgb_bytes[idx..].windows(5).position(|w| w == b".mdl\0") {
            let end = idx + rel + 4;
            let start = lgb_bytes[..end]
                .iter()
                .rposition(|&b| b == 0)
                .map_or(0, |p| p + 1);
            if let Ok(path) = std::str::from_utf8(&lgb_bytes[start..end])
                && path.starts_with("bg")
                && let Some(mdl_bytes) = assets.try_read_bytes(path)
                && let Ok(mdl) = crate::assets::mdl::RawMdl::parse(&mdl_bytes)
            {
                assert!(mdl.model_clip_distance.is_finite() && mdl.model_clip_distance >= 0.0);
                checked += 1;
                if checked >= 8 {
                    break;
                }
            }
            idx = end + 1;
        }
        assert!(checked > 0, "expected readable MDLs from h1i3 bg.lgb");
    }
}

#[test]
fn r10_omni_shadow_20_slots_fov140_bias() {
    use crate::assets::env::ZoneEnvironment;
    use crate::renderer::{
        MAX_OMNI_SHADOWS, RETAIL_SHADOW_BIAS_PARAM, TETRA_HALF_FOV_TAN, compute_shadow_near_far,
        pack_local_light_param_with_slot, rank_shadow_candidates, step_shadow_fade,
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
        from_furniture: false,
        owner_furniture_id: None,
        is_chandelier: false,
        base_visible: true,
        base_light_active: true,
        visible: true,
        anim_seed: 0,
        anim_chain: Vec::new(),
        texture_path: None,
        follows_directional_light: false,
        ssao_omnishadows: true,
        shadow_plane_near: 0.05,
        plane_extents: [4.0, 1.0],
    };

    let (near, far) = compute_shadow_near_far(&make_light(Vec3::ZERO, true, SceneLightShape::Line));
    assert!((near - 0.1).abs() < 1e-6, "min ShadowPlaneNear clamp is 0.1");
    assert!((far - 12.0).abs() < 1e-4, "Line adds 0.5*sx to ShadowPlaneFar");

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
        Mat4::IDENTITY,
        Mat4::IDENTITY,
        Mat4::IDENTITY,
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
    use crate::renderer::{build_unit_box_mesh, pack_local_light_param_with_slot};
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
        from_furniture: false,
        owner_furniture_id: None,
        is_chandelier: false,
        base_visible: true,
        base_light_active: true,
        visible: true,
        anim_seed: 0,
        anim_chain: Vec::new(),
        texture_path: None,
        follows_directional_light: false,
        ssao_omnishadows: true,
        shadow_plane_near: 0.2,
        plane_extents: [4.0, 1.0],
    };

    let eval_env = ZoneEnvironment::default().evaluate(12.0);
    let cb = pack_local_light_param_with_slot(
        &line_light,
        &eval_env,
        Mat4::IDENTITY,
        Mat4::IDENTITY,
        Mat4::IDENTITY,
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
fn r10_env_orbit_and_lvb_weather_u16() {
    use crate::assets::env::{compute_retail_sun_moon_dir, extract_lvb_weather_ids_u16};

    let (noon_dir, is_day_noon) =
        compute_retail_sun_moon_dir(12.0 * 3600.0, 35.683, 1.0, 0.0, 10.0, 2.0);
    assert!(is_day_noon);
    assert!((noon_dir.length() - 1.0).abs() < 1e-5);
    assert!(noon_dir.y > 0.5, "sun direction points up at noon: {noon_dir:?}");

    let (midnight_dir, is_day_mid) =
        compute_retail_sun_moon_dir(0.0, 35.683, 1.0, 0.0, 10.0, 2.0);
    assert!(!is_day_mid);
    assert!((midnight_dir.length() - 1.0).abs() < 1e-5);

    // Synthetic LVB1/SCN1 header with weather_ids_offset at gen_pos+64
    let mut lvb = vec![0u8; 0x100];
    lvb[0..4].copy_from_slice(b"LVB1");
    lvb[12..16].copy_from_slice(b"SCN1");
    let gen_pos = 0x50usize;
    let w_pos = 0xA0usize;
    lvb[12 + 16..12 + 20].copy_from_slice(&((gen_pos as i32) - (12 + 8)).to_le_bytes());
    lvb[gen_pos + 64..gen_pos + 68].copy_from_slice(&((w_pos - gen_pos) as i32).to_le_bytes());
    lvb[w_pos..w_pos + 2].copy_from_slice(&0u16.to_le_bytes());
    lvb[w_pos + 2..w_pos + 4].copy_from_slice(&2u16.to_le_bytes());
    lvb[w_pos + 4..w_pos + 6].copy_from_slice(&7u16.to_le_bytes());

    let ids = extract_lvb_weather_ids_u16(&lvb);
    assert_eq!(&ids[..3], &[0, 2, 7]);

    if let Ok(mut assets) = crate::assets::GameAssets::open(std::path::Path::new(
        r"D:\SquareEnix\FINAL FANTASY XIV - A Realm Reborn\game",
    )) && let Some(h1i3) = assets.try_read_bytes("bg/ffxiv/hou_xx/ind/h1i3/level/h1i3.lvb")
    {
        let real_ids = extract_lvb_weather_ids_u16(&h1i3);
        assert_eq!(real_ids[1], 2, "h1i3 housing indoor weather slot 1 is Fair Skies (2)");
    }
}

#[test]
#[expect(clippy::cognitive_complexity, reason = "remediation: keep per-texture assertions together through the test-module migration")]
fn r11_system_textures_9_loaded() {
    use crate::renderer::SYSTEM_TEXTURE_PATHS;
    use crate::renderer::omni_shadow::{TETRA_FACES, d3d11_cubemap_face_dir};
    use physis::ReadableFile;
    use physis::tex::{Texture, TextureAttribute, TextureFormat};

    let dir = Path::new(GAME_DIR);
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
                    let src = &tex.data[slice0.start + face * face_bytes..slice0.start + (face + 1) * face_bytes];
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

    let dir = Path::new(GAME_DIR);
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
    assert_eq!(crate::renderer::dxbc_ps_output_count(&g_semi_ps.bytecode), 2);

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

    let dir = Path::new(GAME_DIR);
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
fn r12_bg_shpk_feature_keys() {
    use crate::assets::shpk::{
        BG_KEY_APPLY_DETAIL_MAP, BG_KEY_APPLY_DITHER_CLIP, BG_KEY_APPLY_WAVING_ANIM,
        BG_KEY_GET_NORMAL_MAP, BG_KEY_GET_VELOCITY, BG_VAL_DETAIL_MAP_DISABLE,
        BG_VAL_DETAIL_MAP_ENABLE, BG_VAL_DITHER_CLIP_ON, BG_VAL_NORMAL_MAP_OFF,
        BG_VAL_NORMAL_MAP_ON, BG_VAL_NORMAL_MAP_PARALLAX, BG_VAL_VELOCITY_MOVABLE,
        BG_VAL_WAVING_ANIM_ON,
    };
    use crate::renderer::{build_bg_scene_overrides, dxbc_ps_output_count};

    let ov_default = build_bg_scene_overrides(0, true, false, false);
    assert_eq!(
        ov_default,
        vec![(BG_KEY_APPLY_DETAIL_MAP, BG_VAL_DETAIL_MAP_ENABLE)]
    );

    let ov_parallax = build_bg_scene_overrides(0x01, true, false, false);
    assert_eq!(
        ov_parallax,
        vec![
            (BG_KEY_GET_NORMAL_MAP, BG_VAL_NORMAL_MAP_PARALLAX),
            (BG_KEY_APPLY_DETAIL_MAP, BG_VAL_DETAIL_MAP_ENABLE),
        ]
    );

    let ov_norm_only = build_bg_scene_overrides(0x03 | 0x20000 | 0x0C, true, true, true);
    assert_eq!(
        ov_norm_only,
        vec![
            (BG_KEY_GET_NORMAL_MAP, BG_VAL_NORMAL_MAP_ON),
            (BG_KEY_APPLY_DETAIL_MAP, BG_VAL_DETAIL_MAP_DISABLE),
            (BG_KEY_APPLY_WAVING_ANIM, BG_VAL_WAVING_ANIM_ON),
            (BG_KEY_APPLY_DITHER_CLIP, BG_VAL_DITHER_CLIP_ON),
            (BG_KEY_GET_VELOCITY, BG_VAL_VELOCITY_MOVABLE),
        ]
    );

    let ov_no_parallax = build_bg_scene_overrides(0x01, false, false, false);
    assert!(ov_no_parallax.contains(&(BG_KEY_GET_NORMAL_MAP, BG_VAL_NORMAL_MAP_ON)));

    let dir = Path::new(GAME_DIR);
    if !dir.exists() {
        println!("Skipping SqPack bg/bgdecal check: game dir missing");
        return;
    }
    let mut assets = GameAssets::open(dir).unwrap();
    let bg_bytes = assets.read_bytes("shader/sm5/shpk/bg.shpk").unwrap();
    let bg = ShpkPackage::parse("shader/sm5/shpk/bg.shpk", &bg_bytes).unwrap();

    let p_off = bg
        .select_main_pass_with_scene_keys(
            &[
                (BG_KEY_GET_NORMAL_MAP, BG_VAL_NORMAL_MAP_OFF),
                (BG_KEY_APPLY_DETAIL_MAP, BG_VAL_DETAIL_MAP_DISABLE),
            ],
            &[],
        )
        .expect("bg NormalOff/DetailOff");
    let p_on = bg
        .select_main_pass_with_scene_keys(
            &[
                (BG_KEY_GET_NORMAL_MAP, BG_VAL_NORMAL_MAP_ON),
                (BG_KEY_APPLY_DETAIL_MAP, BG_VAL_DETAIL_MAP_DISABLE),
            ],
            &[],
        )
        .expect("bg NormalOn/DetailOff");
    let p_para = bg
        .select_main_pass_with_scene_keys(
            &[
                (BG_KEY_GET_NORMAL_MAP, BG_VAL_NORMAL_MAP_PARALLAX),
                (BG_KEY_APPLY_DETAIL_MAP, BG_VAL_DETAIL_MAP_DISABLE),
            ],
            &[],
        )
        .expect("bg Parallax/DetailOff");
    let p_detail = bg
        .select_main_pass_with_scene_keys(
            &[
                (BG_KEY_GET_NORMAL_MAP, BG_VAL_NORMAL_MAP_ON),
                (BG_KEY_APPLY_DETAIL_MAP, BG_VAL_DETAIL_MAP_ENABLE),
            ],
            &[],
        )
        .expect("bg NormalOn/DetailEn");

    assert_ne!(p_off.ps_index, p_on.ps_index);
    assert_ne!(p_on.ps_index, p_para.ps_index);
    assert_ne!(p_on.ps_index, p_detail.ps_index);

    let decal_bytes = assets.read_bytes("shader/sm5/shpk/bgdecal.shpk").unwrap();
    let decal = ShpkPackage::parse("shader/sm5/shpk/bgdecal.shpk", &decal_bytes).unwrap();
    let decal_pass = decal
        .select_pass_by_id(&[], &[], PASS_G_OPAQUE)
        .expect("bgdecal PASS_G_OPAQUE");
    let decal_ps = &decal.pixel_shaders[decal_pass.ps_index as usize];
    assert_eq!(dxbc_ps_output_count(&decal_ps.bytecode), 4);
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

    let dir = Path::new(GAME_DIR);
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
fn r12_apricot_shpk_native_load() {
    use crate::renderer::{
        APRICOT_PASS_0, APRICOT_SAMPLER_DOF_LUT, APRICOT_SAMPLER_TONEMAP, APRICOT_SHPK_PATHS,
        ApricotRenderBucket, bucket_from_avfx_layer, dxbc_ps_output_count,
    };

    assert_eq!(bucket_from_avfx_layer(0), ApricotRenderBucket::Pass11MainVfx);
    assert_eq!(bucket_from_avfx_layer(3), ApricotRenderBucket::Pass11MainVfx);
    assert_eq!(
        bucket_from_avfx_layer(4),
        ApricotRenderBucket::Pass6PostComposite
    );
    assert_eq!(bucket_from_avfx_layer(5), ApricotRenderBucket::Pass7SkyLayer);
    assert_eq!(bucket_from_avfx_layer(8), ApricotRenderBucket::Pass15Overlay);
    assert_eq!(bucket_from_avfx_layer(9), ApricotRenderBucket::Pass8PreWater);
    assert_eq!(bucket_from_avfx_layer(10), ApricotRenderBucket::Pass9PostSsr);
    assert_eq!(bucket_from_avfx_layer(11), ApricotRenderBucket::Pass10PostFog);

    let dir = Path::new(GAME_DIR);
    if !dir.exists() {
        println!("Skipping SqPack apricot_*.shpk check: game dir missing");
        return;
    }
    let mut assets = GameAssets::open(dir).unwrap();
    for path in APRICOT_SHPK_PATHS {
        let bytes = assets.read_bytes(path).unwrap();
        let pkg = ShpkPackage::parse(path, &bytes).unwrap();
        let pass = pkg
            .select_pass_by_id(&[], &[], APRICOT_PASS_0)
            .unwrap_or_else(|| panic!("{path} missing PASS_0"));
        let ps = &pkg.pixel_shaders[pass.ps_index as usize];
        assert_eq!(
            dxbc_ps_output_count(&ps.bytecode),
            2,
            "{path} PS should output SV_Target0 + SV_Target1"
        );
        let has_tm = ps
            .samplers
            .iter()
            .chain(ps.textures.iter())
            .any(|r| r.id == APRICOT_SAMPLER_TONEMAP);
        let has_dof = ps
            .samplers
            .iter()
            .chain(ps.textures.iter())
            .any(|r| r.id == APRICOT_SAMPLER_DOF_LUT);
        assert!(has_tm, "{path} missing g_ToneMapSampler");
        assert!(has_dof, "{path} missing g_DofLutSampler");
    }
}

#[test]
fn sprint_toggle_auto_stops_when_movement_ends() {
    use crate::window::SprintState;

    let mut s = SprintState::default();
    assert!(!s.active);
    assert_eq!(s.step(false), 1.0);
    assert_eq!(s.step(true), 1.0);

    // Activate sprint while moving -> stays 3x until movement stops
    s.toggle();
    assert!(s.active);
    assert_eq!(s.step(true), 3.0);
    assert_eq!(s.step(true), 3.0);
    assert_eq!(s.step(false), 1.0);
    assert!(!s.active);
    assert_eq!(s.step(true), 1.0);

    // Toggle off manually while moving
    s.toggle();
    assert_eq!(s.step(true), 3.0);
    s.toggle();
    assert!(!s.active);
    assert_eq!(s.step(true), 1.0);
    assert_eq!(s.step(false), 1.0);

    // Arm sprint while stationary -> applies once movement starts -> clears when movement ends
    s.toggle();
    assert!(s.active);
    assert_eq!(s.step(false), 1.0);
    assert!(s.active);
    assert_eq!(s.step(true), 3.0);
    assert!(s.active);
    assert_eq!(s.step(false), 1.0);
    assert!(!s.active);

    // Explicit reset clears primed state
    s.toggle();
    assert!(s.active);
    s.reset();
    assert!(!s.active);
    assert_eq!(s.step(true), 1.0);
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

    let dir = Path::new(GAME_DIR);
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
fn r13_db_enable_ssao() {
    let db = Path::new(DB_PATH);
    if !db.exists() {
        println!("Skipping r13_db_enable_ssao: DB missing");
        return;
    }
    let estate_data = load_estate(db, 34_000_003).expect("load_estate 34000003");
    assert!(
        estate_data.estate.enable_ssao,
        "Expected estate 34000003 enable_ssao = true in world.db"
    );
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

    let dir = Path::new(GAME_DIR);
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
fn r14_avfx_fresnel_and_uv_rot_parse() {
    use crate::assets::avfx::{AvfxBlendMode, parse_avfx};

    assert_ne!(AvfxBlendMode::Subtract, AvfxBlendMode::Multiply);
    assert_ne!(AvfxBlendMode::Screen, AvfxBlendMode::Additive);

    let dir = Path::new(GAME_DIR);
    if !dir.exists() {
        println!("Skipping R14 SqPack AVFX Fresnel check: game dir missing");
        return;
    }
    let mut assets = GameAssets::open(dir).unwrap();
    let bytes = assets
        .read_bytes("bgcommon/hou/common/vfx_hou_ind1/eff/igene_0452_y.avfx")
        .unwrap();
    let parsed = parse_avfx(&bytes);
    assert!(
        !parsed.particles.is_empty(),
        "expected parsed particles in igene_0452_y.avfx"
    );
    let p0 = &parsed.particles[0];
    assert_eq!(p0.fresnel.fresnel_type, 1, "expected FrsT == 1 on Ptcl[0]");
    assert!(
        !p0.fresnel.exp_curve.keys.is_empty(),
        "expected non-empty FrC exp curve on Ptcl[0]"
    );
    assert!(
        !p0.fresnel.col_begin_rgb.keys.is_empty(),
        "expected non-empty ColB RGB curve on Ptcl[0]"
    );
    assert!(
        !p0.fresnel.col_end_rgb.keys.is_empty(),
        "expected non-empty ColE RGB curve on Ptcl[0]"
    );
}

#[test]
fn r14_envb_wind_wetness_lightshaft_and_envspace() {
    use crate::assets::env::{
        LightShaftKey, WetnessKey, WindKey, ZoneEnvLocation, ZoneEnvSpace, ZoneEnvironment,
    };
    use glam::Vec3;

    let env = ZoneEnvironment {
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
        wind_keys: vec![WindKey {
            time_sec: 43200.0,
            azimuth_deg: 90.0,
            min_strength: 0.4,
            max_strength: 0.8,
            wavelength: 12.0,
        }],
        wetness_keys: vec![WetnessKey {
            time_sec: 43200.0,
            world_wetness_0: 0.4,
            world_wetness_1: 0.2,
        }],
        lightshaft_keys: vec![LightShaftKey {
            time_sec: 43200.0,
            color_rgb: [0.9, 0.8, 0.6],
            radiance_rgb: [1.0, 0.9, 0.7],
            scale: 1.5,
            param: 1.0,
        }],
        ..ZoneEnvironment::default()
    };

    let paths = env.unique_env_map_paths();
    assert_eq!(paths, vec!["cube_a.tex".to_string(), "cube_b.tex".to_string()]);
    assert_eq!(env.select_env_location_slice(Vec3::new(0.0, 0.0, 0.0)), 0);
    assert_eq!(env.select_env_location_slice(Vec3::new(10.0, 1.0, 10.0)), 1);

    let eval = env.evaluate(12.0);
    assert!((eval.wind_dir_world.length() - 1.0).abs() < 1e-4);
    assert!((eval.wind_dir_world.x - 1.0).abs() < 1e-4);
    assert!((eval.wind_strength - 0.6).abs() < 1e-4);
    assert!((eval.wetness_0 - 0.4).abs() < 1e-4);
    assert!((eval.wetness_1 - 0.2).abs() < 1e-4);
    assert!(eval.lightshaft_present);
    assert!((eval.lightshaft_color[0] - 0.9).abs() < 1e-4);
    assert!((eval.lightshaft_scale - 1.5).abs() < 1e-4);
}

#[test]
fn r15_interior_window_door_style_and_stain() {
    let game = Path::new(GAME_DIR);
    let db = Path::new(DB_PATH);
    if !game.exists() || !db.exists() {
        println!("Skipping test: game dir or world.db missing");
        return;
    }
    let mut assets = GameAssets::open(game).expect("open GameAssets");
    assert!(
        !assets.exterior_fixtures.is_empty(),
        "expected HousingExterior fixtures"
    );
    let win_sgb = assets
        .interior_window_sgb(2569)
        .expect("expected interior window SGB for 2569");
    assert!(win_sgb.contains("_ci_"), "win_sgb={win_sgb}");
    let dor_sgb = assets
        .interior_door_sgb(519)
        .expect("expected interior door SGB for 519");
    assert!(dor_sgb.contains("_ci_"), "dor_sgb={dor_sgb}");
    let dor_back_sgb = assets
        .interior_door_back_sgb(519)
        .expect("expected interior door back SGB for 519");
    assert!(dor_back_sgb.contains("_cb_"), "dor_back_sgb={dor_back_sgb}");

    let ov = InteriorOverrides {
        window_style: Some(2569),
        window_stain: Some(35),
        door_style: Some(519),
        door_stain: Some(41),
    };
    let scene = Scene::build_estate(&mut assets, Some(db), 34_000_003, true, None, &ov, 0)
        .expect("build styled estate 34000003");
    let win_items: Vec<_> = scene
        .draw_items
        .iter()
        .filter(|d| d.mdl_path.contains("wid") && d.stain_linear != [1.0, 1.0, 1.0])
        .collect();
    assert!(!win_items.is_empty(), "expected styled dyed window items");
    let dor_items: Vec<_> = scene
        .draw_items
        .iter()
        .filter(|d| d.mdl_path.contains("dor") && d.stain_linear != [1.0, 1.0, 1.0])
        .collect();
    assert!(!dor_items.is_empty(), "expected styled dyed door items");

    let f1i3_scene = Scene::build_estate(
        &mut assets,
        Some(db),
        34_000_003,
        true,
        Some(344),
        &InteriorOverrides::default(),
        0,
    )
    .expect("build f1i3 territory 344");
    assert!(
        f1i3_scene
            .draw_items
            .iter()
            .any(|d| d.mdl_path.contains("_f1_wl_") || d.mdl_path.contains("_f1_fl_")),
        "expected f1i3 floor/wall items"
    );
}

#[test]
fn r15_custom_material_and_aquarium_parse() {
    let game = Path::new(GAME_DIR);
    if !game.exists() {
        println!("Skipping test: game dir not present");
        return;
    }
    let mut assets = GameAssets::open(game).expect("open GameAssets");

    let painting = Scene::build_table_only(
        &mut assets,
        Some(1538),
        0,
        &TableCustomOptions {
            material_key: 1358,
            ..Default::default()
        },
    )
    .expect("build painting cat 1538");
    let overridden = painting
        .draw_items
        .iter()
        .flat_map(|d| d.material_overrides.values())
        .any(|p| p.contains("pic/ta/") && !p.contains("/0000/"));
    assert!(
        overridden,
        "expected custom painting MTRL override for cat 1538 key 1358"
    );

    let vase = Scene::build_table_only(
        &mut assets,
        Some(220),
        0,
        &TableCustomOptions {
            material_key: 1,
            ..Default::default()
        },
    )
    .expect("build vase cat 220");
    assert!(
        vase.draw_items
            .iter()
            .any(|d| d.mdl_path.contains("han_f4_m0101")),
        "expected custom child flower MDL han_f4_m0101 in vase cat 220 key 1"
    );

    let fish_sgb = assets
        .resolve_aquarium_fish_sgb(2)
        .expect("resolve AquariumFish row 2");
    assert!(
        fish_sgb.ends_with("fsh_sm_m0040.sgb"),
        "expected fsh_sm_m0040.sgb, got {fish_sgb}"
    );

    let aqua = Scene::build_table_only(
        &mut assets,
        Some(456),
        0,
        &TableCustomOptions {
            aquarium_fish: vec![2],
            aquarium_trim: 1,
            aquarium_water: 1,
            ..Default::default()
        },
    )
    .expect("build Tier 4 aquarium cat 456");
    assert!(
        !aqua.draw_items.iter().any(|d| d.mdl_path.contains("_bas00.mdl")),
        "_bas00.mdl should be replaced when trim_id > 0"
    );
    assert!(
        aqua.draw_items.iter().any(|d| d.mdl_path.contains("aqa_ll_bas01")),
        "expected trim MDL aqa_ll_bas01 in aquarium"
    );
    assert!(
        aqua.draw_items.iter().any(|d| d.mdl_path.contains("fsh_sm_m0040")),
        "expected fish MDL fsh_sm_m0040 in aquarium"
    );
    assert!(
        aqua.draw_items
            .iter()
            .any(|d| d.mdl_path.contains("fsh_sm_m0040") && !d.anim_chain.is_empty()),
        "expected non-empty swim anim_chain on fish"
    );
}

#[test]
fn r15_sgb_loop_timeline_eval() {
    use crate::scene::sgb_timeline::evaluate_sgb_timelines;
    let game = Path::new(GAME_DIR);
    if !game.exists() {
        println!("Skipping test: game dir not present");
        return;
    }
    let mut assets = GameAssets::open(game).expect("open GameAssets");

    let m0776 = assets
        .read_bytes("bgcommon/hou/indoor/general/0776/asset/fun_b0_m0776.sgb")
        .unwrap();
    let tl_776 = evaluate_sgb_timelines(&m0776, 0);
    let track_776 = tl_776
        .tracks
        .values()
        .find_map(|n| n.tmfc.as_ref())
        .expect("expected TMFC track in m0776");
    let (_, rot0, _) = track_776.eval(0.0, [0.0; 3], [0.0; 3], [1.0; 3]);
    let (_, rot35, _) = track_776.eval(3.5, [0.0; 3], [0.0; 3], [1.0; 3]);
    assert!(
        (rot35[1] - rot0[1]).abs() > 1.0,
        "expected m0776 rotY change over 3.5s: rot0={}, rot35={}",
        rot0[1],
        rot35[1]
    );

    let m1178 = assets
        .read_bytes("bgcommon/hou/indoor/general/1178/asset/fun_b0_m1178.sgb")
        .unwrap();
    let tl_1178 = evaluate_sgb_timelines(&m1178, 0);
    let em_track = tl_1178
        .tracks
        .values()
        .find_map(|n| n.emissive.as_ref())
        .expect("expected C110 BoolTrack in m1178");
    assert!(!em_track.eval(0.0, true));
    assert!(em_track.eval(0.15, false));
    assert!(
        tl_1178.tracks.values().any(|n| n.tmfc.is_some()),
        "expected TMFC gear tracks in m1178"
    );

    let m0040 = assets
        .read_bytes("bgcommon/hou/indoor/gyo/sm/0040/asset/fsh_sm_m0040.sgb")
        .unwrap();
    let tl_40 = evaluate_sgb_timelines(&m0040, 0);
    assert!(
        tl_40.tracks.values().any(|n| n.tmfc.is_some()),
        "expected TMFC swim track in fsh_sm_m0040"
    );
}

#[test]
fn r15_bgskin_joint_palette() {
    use crate::assets::skeleton::{
        JointMatrix3x4, MAX_SKIN_JOINTS, PapClipInfo, SkeletonRig, pack_identity_joint_palette,
    };
    use crate::renderer::gpu_cache::VsSrvRole;

    assert_eq!(std::mem::size_of::<JointMatrix3x4>(), 48);
    let palette = pack_identity_joint_palette(MAX_SKIN_JOINTS);
    assert_eq!(palette.len(), MAX_SKIN_JOINTS);
    assert_eq!(palette[0], JointMatrix3x4::IDENTITY);

    let game = Path::new(GAME_DIR);
    if !game.exists() {
        println!("Skipping test: game dir not present");
        return;
    }
    let mut assets = GameAssets::open(game).expect("open GameAssets");

    let mdl_bytes = assets
        .read_bytes("chara/human/c0101/obj/body/b0001/model/c0101b0001_top.mdl")
        .unwrap();
    let mdl = RawMdl::parse(&mdl_bytes).expect("parse skinned MDL");
    assert!(!mdl.bone_names.is_empty(), "expected bone_names in MDL");
    assert!(!mdl.bone_tables.is_empty(), "expected bone_tables in MDL");

    let sklb_bytes = assets
        .read_bytes("chara/human/c0101/skeleton/base/b0001/skl_c0101b0001.sklb")
        .unwrap();
    let rig = SkeletonRig::parse_sklb(&sklb_bytes).expect("parse SKLB");
    assert!(!rig.bones.is_empty(), "expected bones in SKLB");
    let bind_mats = rig.bind_pose_skin_matrices(&mdl.bone_names, &mdl.bone_tables[0]);
    assert_eq!(bind_mats.len(), mdl.bone_tables[0].len());
    for m in &bind_mats {
        assert!((m.w_axis.w - 1.0).abs() < 1e-4);
    }

    let pap_bytes = assets
        .read_bytes("chara/human/c0101/animation/a0001/bt_common/resident/idle.pap")
        .unwrap();
    let pap = PapClipInfo::parse_pap(&pap_bytes).expect("parse PAP");
    assert!(!pap.clips.is_empty(), "expected clips in PAP");

    let shpk_bytes = assets.read_bytes("shader/sm5/shpk/bgskin.shpk").unwrap();
    let pkg = ShpkPackage::parse("shader/sm5/shpk/bgskin.shpk", &shpk_bytes).unwrap();
    let has_joint_srv = pkg.vertex_shaders.iter().any(|vs| {
        vs.textures
            .iter()
            .any(|t| VsSrvRole::from_name(&t.name) == Some(VsSrvRole::JointMatrixArray) && t.slot == 0)
    });
    assert!(has_joint_srv, "expected g_JointMatrixArray VS SRV at slot 0 in bgskin.shpk");
}

#[test]
fn r16_apricot_scene_key_selector_matrix() {
    use crate::renderer::vfx::native_apricot::{
        APRICOT_PASS_0, APRICOT_SHPK_PATHS, ApricotSceneRequest, ApricotShpkKind,
        build_apricot_scene_keys,
    };

    let game = Path::new(GAME_DIR);
    if !game.exists() {
        println!("Skipping test: game dir not present");
        return;
    }
    let mut assets = GameAssets::open(game).expect("open GameAssets");

    let mut load = |path: &str| {
        let bytes = assets.read_bytes(path).expect(path);
        ShpkPackage::parse(path, &bytes).expect("parse apricot shpk")
    };
    let powder = load(APRICOT_SHPK_PATHS[0]);
    let shape = load(APRICOT_SHPK_PATHS[1]);
    let model = load(APRICOT_SHPK_PATHS[2]);
    let light_model = load(APRICOT_SHPK_PATHS[3]);

    let has_ps_cb = |pkg: &ShpkPackage, kind: ApricotShpkKind, req: ApricotSceneRequest, id: u32| {
        let (ov, hard) = build_apricot_scene_keys(kind, &req);
        let pass = pkg
            .select_pass_weighted(&ov, &hard, APRICOT_PASS_0)
            .expect("select pass");
        pkg.pixel_shaders[pass.ps_index as usize]
            .cbs
            .iter()
            .any(|c| c.id == id)
    };
    let has_ps_tex = |pkg: &ShpkPackage, kind: ApricotShpkKind, req: ApricotSceneRequest, id: u32| {
        let (ov, hard) = build_apricot_scene_keys(kind, &req);
        let pass = pkg
            .select_pass_weighted(&ov, &hard, APRICOT_PASS_0)
            .expect("select pass");
        let ps = &pkg.pixel_shaders[pass.ps_index as usize];
        ps.textures.iter().any(|t| t.id == id) || ps.samplers.iter().any(|s| s.id == id)
    };

    // Model + screen_refract -> g_SamplerColor1 + g_PS_ModelSpecificParameters
    let req_refract = ApricotSceneRequest {
        screen_refract: true,
        ..Default::default()
    };
    assert!(has_ps_tex(&model, ApricotShpkKind::Model, req_refract, 0x77B7_4A36));
    assert!(has_ps_cb(&model, ApricotShpkKind::Model, req_refract, 0x1FEB_F18F));

    // Model + color1 + soft_particle -> g_SamplerDepth + g_PS_ViewProjectionInverseMatrix
    let req_soft = ApricotSceneRequest {
        color1_en: true,
        soft_particle: true,
        ..Default::default()
    };
    assert!(has_ps_tex(&model, ApricotShpkKind::Model, req_soft, 0x2C8F_F4B0));
    assert!(has_ps_cb(&model, ApricotShpkKind::Model, req_soft, 0xAC2A_66C9));

    // Model + 2 point lights -> g_PS_ModelLightParameters
    let req_pt = ApricotSceneRequest {
        point_light_count: 2,
        ..Default::default()
    };
    assert!(has_ps_cb(&model, ApricotShpkKind::Model, req_pt, 0x988D_1ABE));

    // Model + color1 + color2 + distortion -> Color1, Color2, Distortion
    let req_multi = ApricotSceneRequest {
        color1_en: true,
        color2_en: true,
        dist_en: true,
        dist_t1: true,
        ..Default::default()
    };
    assert!(has_ps_tex(&model, ApricotShpkKind::Model, req_multi, 0x77B7_4A36));
    assert!(has_ps_tex(&model, ApricotShpkKind::Model, req_multi, 0xEEBE_1B8C));
    assert!(has_ps_tex(&model, ApricotShpkKind::Model, req_multi, 0xD703_3544));

    // Powder + color1 + color2alpha -> Color1
    let req_powder = ApricotSceneRequest {
        color1_en: true,
        color1_c2a: true,
        ..Default::default()
    };
    assert!(has_ps_tex(&powder, ApricotShpkKind::Powder, req_powder, 0x77B7_4A36));

    // Shape + color1 + dist + uv_scale_1000 -> Color1 & Distortion
    let req_shape = ApricotSceneRequest {
        color1_en: true,
        dist_en: true,
        dist_t1: true,
        uv_scale_1000: true,
        ..Default::default()
    };
    assert!(has_ps_tex(&shape, ApricotShpkKind::Shape, req_shape, 0x77B7_4A36));
    assert!(has_ps_tex(&shape, ApricotShpkKind::Shape, req_shape, 0xD703_3544));

    // LightModel + color1 -> Color1
    let req_lm = ApricotSceneRequest {
        color1_en: true,
        ..Default::default()
    };
    assert!(has_ps_tex(&light_model, ApricotShpkKind::LightModel, req_lm, 0x77B7_4A36));
}

#[test]
fn r16_apricot_cb_pack_sizes_and_offsets() {
    use glam::{Mat4, Vec3};
    use std::mem::{size_of, size_of_val};
    use crate::renderer::vfx::native_apricot::{
        ApricotPowderVertex, ApricotShapeVertex, pack_apricot_decal_specific,
        pack_apricot_document_params, pack_apricot_dof_coc_param, pack_apricot_instance_extra,
        pack_apricot_mat4, pack_apricot_model_light_params, pack_apricot_model_specific,
        pack_apricot_per_instance, pack_apricot_ps_parameters, pack_apricot_shading_params,
        pack_apricot_tonemap_param, pack_apricot_uv_transform,
    };

    assert_eq!(size_of::<ApricotPowderVertex>(), 60);
    assert_eq!(size_of::<ApricotShapeVertex>(), 80);

    let m = pack_apricot_mat4(Mat4::IDENTITY);
    let inst = pack_apricot_per_instance(Mat4::IDENTITY, 0.25, [1.0; 4]);
    let doc = pack_apricot_document_params(1280.0, 720.0, 1.5, [1.0; 4], [0.0; 4], [0.1, 1000.0, 0.0, 1.0]);
    let ms_on = pack_apricot_model_specific(
        Vec3::new(1.0, 2.0, 3.0),
        true,
        2.5,
        [0.1, 0.2, 0.3, 0.4],
        [0.5, 0.6, 0.7, 0.8],
        Vec3::ZERO,
        [0.37, 0.61],
    );
    let ms_off = pack_apricot_model_specific(
        Vec3::ZERO,
        false,
        2.5,
        [0.0; 4],
        [0.0; 4],
        Vec3::ZERO,
        [0.25, 0.75],
    );
    let ml = pack_apricot_model_light_params(
        [0.2, 0.3, 0.4],
        Vec3::Y,
        [0.5, 0.6, 0.7],
        Some((Vec3::new(1.0, 2.0, 3.0), [1.1, 1.2, 1.3], 5.0)),
        Some((Vec3::new(-4.0, 5.0, 6.0), [2.1, 2.2, 2.3], 8.0)),
    );
    let uv_id = pack_apricot_uv_transform(&[], 0.0, false, false);
    let uv_decal = pack_apricot_uv_transform(&[], 0.0, false, true);
    let ps_p = pack_apricot_ps_parameters(0.15, 0.0, 0.0, 1.0);
    let shade = pack_apricot_shading_params([0.1; 3], [0.2; 3], Vec3::Z);
    let dec = pack_apricot_decal_specific([1.0; 4], [0.5; 4]);
    let tm = pack_apricot_tonemap_param(0.5, 1.0, 1.0);
    let ex = pack_apricot_instance_extra(1.0, 1.0, 1.0, 0.0, 1.0);
    let dof = pack_apricot_dof_coc_param(0.1, 0.01);

    assert_eq!(size_of_val(&m), 64);
    assert_eq!(size_of_val(&inst), 96);
    assert_eq!(size_of_val(&doc), 80);
    assert_eq!(size_of_val(&ms_on), 96);
    assert_eq!(size_of_val(&ml), 112);
    assert_eq!(size_of_val(&uv_id), 128);
    assert_eq!(size_of_val(&ps_p), 16);
    assert_eq!(size_of_val(&shade), 64);
    assert_eq!(size_of_val(&dec), 32);
    assert_eq!(size_of_val(&tm), 16);
    assert_eq!(size_of_val(&ex), 32);
    assert_eq!(size_of_val(&dof), 16);

    // Check .xyw UV transform centered [-0.5, +0.5] -> [0, 1]: (-0.25, +0.25, 1.0) -> (0.25, 0.75)
    let u = uv_id[0][0] * -0.25 + uv_id[0][1] * 0.25 + uv_id[0][3];
    let v = uv_id[1][0] * -0.25 + uv_id[1][1] * 0.25 + uv_id[1][3];
    assert!((u - 0.25).abs() < 1e-5 && (v - 0.75).abs() < 1e-5);

    // Check decal_centered: (0.0, 0.0, 1.0) -> (0.5, 0.5)
    let du = uv_decal[0][3];
    let dv = uv_decal[1][3];
    assert!((du - 0.5).abs() < 1e-5 && (dv - 0.5).abs() < 1e-5);

    // Check viewport UV & Fresnel toggle in model_specific
    assert!((ms_on[5][0] - 0.37).abs() < 1e-5 && (ms_on[5][1] - 0.61).abs() < 1e-5);
    assert!((ms_on[1][3] - 2.5).abs() < 1e-5);
    assert!((ms_off[1][3]).abs() < 1e-5);

    // Check point light slots in model_light_params
    assert_eq!(ml[3], [1.0, 2.0, 3.0, 0.0]);
    assert_eq!(ml[4], [1.1, 1.2, 1.3, 5.0]);
    assert_eq!(ml[5], [-4.0, 5.0, 6.0, 0.0]);
    assert_eq!(ml[6], [2.1, 2.2, 2.3, 8.0]);
}

#[test]
fn r16_apricot_decal_shpk_load() {
    use crate::renderer::dxbc_ps_output_count;
    use crate::renderer::vfx::native_apricot::{
        APRICOT_DECAL_SHPK_PATHS, APRICOT_PASS_0, ApricotSceneRequest, ApricotShpkKind,
        build_apricot_scene_keys,
    };

    let game = Path::new(GAME_DIR);
    if !game.exists() {
        println!("Skipping test: game dir not present");
        return;
    }
    let mut assets = GameAssets::open(game).expect("open GameAssets");

    let d_bytes = assets.read_bytes(APRICOT_DECAL_SHPK_PATHS[0]).unwrap();
    let d_pkg = ShpkPackage::parse(APRICOT_DECAL_SHPK_PATHS[0], &d_bytes).unwrap();
    let (ov, hard) = build_apricot_scene_keys(ApricotShpkKind::Decal, &ApricotSceneRequest::default());
    let d_pass = d_pkg
        .select_pass_weighted(&ov, &hard, APRICOT_PASS_0)
        .expect("apricot_decal PASS_0");
    let d_ps = &d_pkg.pixel_shaders[d_pass.ps_index as usize];
    assert!(
        d_ps.textures.iter().any(|t| t.id == 0x2C8F_F4B0)
            || d_ps.samplers.iter().any(|s| s.id == 0x2C8F_F4B0),
        "expected g_SamplerDepth on apricot_decal PS"
    );
    assert!(
        d_ps.cbs.iter().any(|c| c.id == 0x3438_DAFC),
        "expected g_PS_DecalSpecificParameters on apricot_decal PS"
    );

    let gb_bytes = assets.read_bytes(APRICOT_DECAL_SHPK_PATHS[1]).unwrap();
    let gb_pkg = ShpkPackage::parse(APRICOT_DECAL_SHPK_PATHS[1], &gb_bytes).unwrap();
    let (ov_gb, hard_gb) =
        build_apricot_scene_keys(ApricotShpkKind::GBufferDecal, &ApricotSceneRequest::default());
    let gb_pass = gb_pkg
        .select_pass_weighted(&ov_gb, &hard_gb, APRICOT_PASS_0)
        .expect("apricot_gbuffer_decal PASS_0");
    let gb_ps = &gb_pkg.pixel_shaders[gb_pass.ps_index as usize];
    assert!(
        gb_ps.textures.iter().any(|t| t.id == 0x2C8F_F4B0)
            || gb_ps.samplers.iter().any(|s| s.id == 0x2C8F_F4B0),
        "expected g_SamplerDepth on apricot_gbuffer_decal PS"
    );
    assert!(
        gb_ps.cbs.iter().any(|c| c.id == 0x3438_DAFC),
        "expected g_PS_DecalSpecificParameters on apricot_gbuffer_decal PS"
    );
    assert!(
        dxbc_ps_output_count(&gb_ps.bytecode) >= 2,
        "expected >= 2 render target outputs on apricot_gbuffer_decal PS"
    );
}

#[test]
fn r17_avfx_emitter_pool_deterministic_step() {
    use glam::Vec3;

    use crate::assets::avfx::{AvfxParticleDesc, AvfxParticleKind};
    use crate::renderer::vfx::sim::{EmitterPoolState, MAX_TRAIL_POINTS, VfxClock};

    let mut clock = VfxClock::default();
    assert_eq!(clock.ticks_to_advance(0.0), (0, false));
    assert_eq!(clock.ticks_to_advance(1.0 / 30.0), (2, false));
    assert_eq!(clock.ticks_to_advance(1.0), (8, false));
    assert_eq!(clock.ticks_to_advance(0.25), (0, true));

    let mut desc = AvfxParticleDesc {
        life_frames: 30.0,
        ..Default::default()
    };
    desc.emit.create_interval.keys = vec![(0.0, 4.0)];
    desc.emit.create_count.keys = vec![(0.0, 2.0)];
    desc.emit.gravity.keys = vec![(0.0, 2.0)];
    desc.emit.inject_speed.keys = vec![(0.0, 3.0)];

    let mut pool_a = EmitterPoolState::new(&desc, 2, 42);
    let mut pool_b = EmitterPoolState::new(&desc, 2, 42);
    assert!(!pool_a.is_persistent);
    for _ in 0..60 {
        pool_a.step_one_tick(&desc);
        pool_b.step_one_tick(&desc);
    }
    assert!(!pool_a.particles.is_empty());
    assert_eq!(pool_a.particles.len(), pool_b.particles.len());
    for (pa, pb) in pool_a.particles.iter().zip(pool_b.particles.iter()) {
        assert!((pa.pos_local - pb.pos_local).length() < 1e-6);
        assert!((pa.vel_local - pb.vel_local).length() < 1e-6);
    }

    let pos_before_sleep = pool_a.particles[0].pos_local;
    pool_a.set_sleeping(true);
    for _ in 0..10 {
        pool_a.step_one_tick(&desc);
    }
    assert_eq!(pool_a.total_ticks, 60);
    assert_eq!(pool_a.particles[0].pos_local, pos_before_sleep);
    pool_a.set_sleeping(false);
    pool_a.step_one_tick(&desc);
    assert_eq!(pool_a.total_ticks, 61);

    let persist_desc = AvfxParticleDesc::default();
    let persist = EmitterPoolState::new(&persist_desc, 1, 7);
    assert!(persist.is_persistent);
    assert!(persist.emitter_age_frames >= 120.0);
    assert!(!persist.particles.is_empty());

    let mut poly_desc = AvfxParticleDesc {
        kind: AvfxParticleKind::Polyline,
        life_frames: 60.0,
        ..Default::default()
    };
    poly_desc.pos_curves[0].keys = vec![(0.0, 0.0), (60.0, 3.0)];
    poly_desc.emit.create_interval.keys = vec![(0.0, 12.0)];
    poly_desc.emit.create_count.keys = vec![(0.0, 1.0)];
    poly_desc.geom.point_count = 16;
    let mut poly_pool = EmitterPoolState::new(&poly_desc, 1, 99);
    assert!(poly_pool.keep_trail);
    for _ in 0..40 {
        poly_pool.step_one_tick(&poly_desc);
    }
    let lead = poly_pool
        .particles
        .iter()
        .max_by_key(|p| p.trail.len())
        .expect("expected active polyline particle");
    assert!(
        lead.trail.len() >= 4 && lead.trail.len() <= MAX_TRAIL_POINTS,
        "unexpected trail len {}",
        lead.trail.len()
    );
    let arc: f32 = lead
        .trail
        .iter()
        .copied()
        .collect::<Vec<Vec3>>()
        .windows(2)
        .map(|w| w[0].distance(w[1]))
        .sum();
    assert!(arc > 0.05, "expected positive polyline arc length, got {arc}");
}

#[test]
fn r17_avfx_ribbon_bind_subemitter_parse() {
    use crate::assets::avfx::{AvfxParticleKind, parse_avfx};

    fn make_chunk(tag: &str, payload: &[u8]) -> Vec<u8> {
        let mut buf = Vec::with_capacity(8 + payload.len() + 3);
        let mut raw_tag = [0u8; 4];
        for (i, b) in tag.as_bytes().iter().take(4).enumerate() {
            raw_tag[3 - i] = *b;
        }
        buf.extend_from_slice(&raw_tag);
        buf.extend_from_slice(&(payload.len() as i32).to_le_bytes());
        buf.extend_from_slice(payload);
        while !buf.len().is_multiple_of(4) {
            buf.push(0);
        }
        buf
    }

    let mut key16 = [0u8; 16];
    key16[12..16].copy_from_slice(&1.75f32.to_le_bytes());
    let keys_chunk = make_chunk("Keys", &key16);
    let x_chunk = make_chunk("X", &keys_chunk);
    let pos_chunk = make_chunk("Pos", &x_chunk);
    let mut bind_payload = Vec::new();
    bind_payload.extend_from_slice(&make_chunk("BnVT", &3i32.to_le_bytes()));
    bind_payload.extend_from_slice(&make_chunk("BPID", &5i32.to_le_bytes()));
    bind_payload.extend_from_slice(&pos_chunk);
    let bind_chunk = make_chunk("Bind", &bind_payload);

    let mut item_rec = Vec::new();
    item_rec.extend_from_slice(&make_chunk("bEna", &1i32.to_le_bytes()));
    item_rec.extend_from_slice(&make_chunk("BdNo", &0i32.to_le_bytes()));
    item_rec.extend_from_slice(&make_chunk("EmNo", &0i32.to_le_bytes()));
    item_rec.resize(84, 0);
    let mut tmln_payload = Vec::new();
    tmln_payload.extend_from_slice(&make_chunk("BnNo", &0i32.to_le_bytes()));
    tmln_payload.extend_from_slice(&make_chunk("Item", &item_rec));
    let tmln_chunk = make_chunk("TmLn", &tmln_payload);

    let mut avfx_body = Vec::new();
    avfx_body.extend_from_slice(&bind_chunk);
    avfx_body.extend_from_slice(&tmln_chunk);
    let synth = make_chunk("AVFX", &avfx_body);
    let parsed_synth = parse_avfx(&synth);
    assert_eq!(parsed_synth.binders.len(), 1);
    assert_eq!(parsed_synth.binders[0].variety, 3);
    assert_eq!(parsed_synth.binders[0].bind_point_id, 5);
    assert!((parsed_synth.binders[0].position[0] - 1.75).abs() < 1e-5);
    assert_eq!(parsed_synth.timeline_binders, vec![0]);

    let game = Path::new(GAME_DIR);
    if !game.exists() {
        println!("Skipping SqPack part: game dir not present");
        return;
    }
    let mut assets = GameAssets::open(game).expect("open GameAssets");

    let rib_scene = Scene::build_table_only(&mut assets, Some(1417), 0, &TableCustomOptions::default())
        .expect("build ribbon catalog 1417");
    let mut found_poly = false;
    for vfx in &rib_scene.vfx_instances {
        let b = assets.read_bytes(&vfx.asset_path).unwrap();
        let p = parse_avfx(&b);
        if p.particles.iter().any(|pt| pt.kind == AvfxParticleKind::Polyline) {
            found_poly = true;
        }
        println!(
            "[r17 test] cat=1417 vfx={} particles={} sub_links={} binders={}",
            vfx.asset_path,
            p.particles.len(),
            p.sub_emitter_links,
            p.binders.len()
        );
    }
    assert!(found_poly, "expected Polyline particle in catalog 1417");

    let laser_scene =
        Scene::build_table_only(&mut assets, Some(460), 0, &TableCustomOptions::default())
            .expect("build laser catalog 460");
    assert!(!laser_scene.vfx_instances.is_empty(), "expected VFX in catalog 460");
    for vfx in &laser_scene.vfx_instances {
        let b = assets.read_bytes(&vfx.asset_path).unwrap();
        let p = parse_avfx(&b);
        println!(
            "[r17 test] cat=460 vfx={} kinds={:?}",
            vfx.asset_path,
            p.particles.iter().map(|pt| pt.kind).collect::<Vec<_>>()
        );
    }

    let sample_names = [
        "igene_1287_j1.avfx",
        "igene_0479_y.avfx",
        "igene_0114_o.avfx",
        "igene_0357_y.avfx",
        "igene_1591_c1.avfx",
        "igene_0010_u.avfx",
    ];
    let mut parsed_named = 0usize;
    let mut saw_sub_links = false;
    let mut saw_extended_geom = false;
    for name in sample_names {
        for dir in [
            "bgcommon/hou/common/vfx_hou_ind1/eff/",
            "bgcommon/hou/common/vfx_hou_ind2/eff/",
        ] {
            let full = format!("{dir}{name}");
            if let Ok(b) = assets.read_bytes(&full) {
                let p = parse_avfx(&b);
                parsed_named += 1;
                if p.sub_emitter_links > 0 {
                    saw_sub_links = true;
                }
                if p.particles.iter().any(|pt| {
                    matches!(
                        pt.kind,
                        AvfxParticleKind::Polyline
                            | AvfxParticleKind::Laser
                            | AvfxParticleKind::Line
                            | AvfxParticleKind::Disc
                            | AvfxParticleKind::DecalRing { .. }
                    )
                }) {
                    saw_extended_geom = true;
                }
                println!(
                    "[r17 test] {full}: ptcls={} sub_links={} binders={} tmln_binders={:?}",
                    p.particles.len(),
                    p.sub_emitter_links,
                    p.binders.len(),
                    p.timeline_binders
                );
                break;
            }
        }
    }
    assert!(parsed_named >= 3, "expected >= 3 named R17 sample .avfx assets in SqPack");
    assert!(
        saw_extended_geom || found_poly,
        "expected extended PrVT geometry across sampled SqPack .avfx assets"
    );
    assert!(
        saw_sub_links,
        "expected ItEm sub-emitter links across sampled SqPack .avfx assets"
    );
}

#[test]
fn r17_avfx_tn_tr_tp_and_pass13_15() {
    use crate::assets::avfx::{ApricotRenderBucket, bucket_from_avfx_layer, parse_avfx};
    use crate::renderer::vfx::native_apricot::{
        APRICOT_PASS_0, APRICOT_SHPK_PATHS, ApricotSceneRequest, ApricotShpkKind,
        build_apricot_scene_keys, pack_apricot_ps_parameters,
    };

    assert_eq!(bucket_from_avfx_layer(12), ApricotRenderBucket::Pass13PostTonemap);
    assert_eq!(bucket_from_avfx_layer(8), ApricotRenderBucket::Pass15Overlay);
    assert_eq!(
        pack_apricot_ps_parameters(0.15, 0.25, 0.6, 1.5),
        [0.15, 0.25, 0.6, 1.5]
    );

    let game = Path::new(GAME_DIR);
    if !game.exists() {
        println!("Skipping SqPack part: game dir not present");
        return;
    }
    let mut assets = GameAssets::open(game).expect("open GameAssets");

    let tn_scene = Scene::build_table_only(&mut assets, Some(111), 0, &TableCustomOptions::default())
        .expect("build catalog 111");
    let mut saw_tn = false;
    let mut saw_tr = false;
    for vfx in &tn_scene.vfx_instances {
        let b = assets.read_bytes(&vfx.asset_path).unwrap();
        let p = parse_avfx(&b);
        for (pi, pt) in p.particles.iter().enumerate() {
            if pt.tn.enabled {
                saw_tn = true;
            }
            if pt.tr.enabled {
                saw_tr = true;
            }
            if pt.tn.enabled || pt.tr.enabled {
                println!(
                    "[r17 test] cat=111 pt[{pi}] kind={:?} dir_lt={} pt_lt={} tn={:?} tr={:?} c3={} c4={}",
                    pt.kind,
                    pt.dir_light_enabled,
                    pt.point_light_enabled,
                    pt.tn_texture_path,
                    pt.tr_texture_path,
                    pt.tc3.enabled,
                    pt.tc4.enabled
                );
            }
        }
    }
    assert!(saw_tn && saw_tr, "expected TN and TR channels on catalog 111");

    let m_bytes = assets.read_bytes(APRICOT_SHPK_PATHS[2]).unwrap();
    let m_pkg = ShpkPackage::parse(APRICOT_SHPK_PATHS[2], &m_bytes).unwrap();
    let m_req = ApricotSceneRequest {
        color1_en: true,
        normal_en: true,
        refl_en: true,
        dir_light: false,
        ..Default::default()
    };
    let (m_ov, m_hard) = build_apricot_scene_keys(ApricotShpkKind::Model, &m_req);
    let m_pass = m_pkg
        .select_pass_weighted(&m_ov, &m_hard, APRICOT_PASS_0)
        .expect("apricot_model TN/TR PASS_0");
    let m_ps = &m_pkg.pixel_shaders[m_pass.ps_index as usize];
    for &(label, tex_id) in &[("Normal", 0x0C5E_C1F1), ("Reflection", 0xF33E_870F)] {
        assert!(
            m_ps.textures.iter().any(|t| t.id == tex_id)
                || m_ps.samplers.iter().any(|s| s.id == tex_id),
            "expected {label} (0x{tex_id:08X}) on apricot_model TN+TR PS"
        );
    }

    let c34_req = ApricotSceneRequest {
        color1_en: true,
        color3_en: true,
        color4_en: true,
        ..Default::default()
    };
    let (c_ov, c_hard) = build_apricot_scene_keys(ApricotShpkKind::Model, &c34_req);
    let c_pass = m_pkg
        .select_pass_weighted(&c_ov, &c_hard, APRICOT_PASS_0)
        .expect("apricot_model TC3/TC4 PASS_0");
    let c_ps = &m_pkg.pixel_shaders[c_pass.ps_index as usize];
    for &(label, tex_id) in &[("Color3", 0x99B9_2B1A), ("Color4", 0x07DD_BEB9)] {
        assert!(
            c_ps.textures.iter().any(|t| t.id == tex_id)
                || c_ps.samplers.iter().any(|s| s.id == tex_id),
            "expected {label} (0x{tex_id:08X}) on apricot_model TC3+TC4 PS"
        );
    }

    let p_req = ApricotSceneRequest {
        color1_en: true,
        palette_en: true,
        ..Default::default()
    };
    let (p_ov, p_hard) = build_apricot_scene_keys(ApricotShpkKind::Model, &p_req);
    let p_pass = m_pkg
        .select_pass_weighted(&p_ov, &p_hard, APRICOT_PASS_0)
        .expect("apricot_model TP PASS_0");
    let p_ps = &m_pkg.pixel_shaders[p_pass.ps_index as usize];
    assert!(
        p_ps.textures.iter().any(|t| t.id == 0x7817_77B1)
            || p_ps.samplers.iter().any(|s| s.id == 0x7817_77B1),
        "expected Palette (0x781777B1) on apricot_model TP PS"
    );

    let s_bytes = assets.read_bytes(APRICOT_SHPK_PATHS[1]).unwrap();
    let s_pkg = ShpkPackage::parse(APRICOT_SHPK_PATHS[1], &s_bytes).unwrap();
    let s_req = ApricotSceneRequest {
        color3_en: true,
        color4_en: true,
        palette_en: true,
        dist_en: true,
        dist_t3: true,
        dist_t4: true,
        ..Default::default()
    };
    let (s_ov, s_hard) = build_apricot_scene_keys(ApricotShpkKind::Shape, &s_req);
    let s_pass = s_pkg
        .select_pass_weighted(&s_ov, &s_hard, APRICOT_PASS_0)
        .expect("apricot_shape TC3/TC4/TP/TD PASS_0");
    let s_ps = &s_pkg.pixel_shaders[s_pass.ps_index as usize];
    for &(label, tex_id) in &[
        ("Color3", 0x99B9_2B1A),
        ("Color4", 0x07DD_BEB9),
        ("Palette", 0x7817_77B1),
        ("Distortion", 0xD703_3544),
    ] {
        assert!(
            s_ps.textures.iter().any(|t| t.id == tex_id)
                || s_ps.samplers.iter().any(|s| s.id == tex_id),
            "expected {label} (0x{tex_id:08X}) on apricot_shape PS"
        );
    }
}

#[test]
fn r18_water_caustics_and_params() {
    use crate::assets::env::ZoneEnvironment;
    use crate::assets::shcd::ShcdProgram;
    use crate::renderer::{pack_caustics_material_param, pack_water_parameter_dynamic};

    let eval = ZoneEnvironment::default().evaluate(12.0);
    let dyn_full = pack_water_parameter_dynamic(1280.0, 720.0, 2.5, true, &eval, 1.0);
    let dyn_dim = pack_water_parameter_dynamic(1280.0, 720.0, 2.5, true, &eval, 0.0);
    let read_f32 = |buf: &[u8], off: usize| f32::from_le_bytes(buf[off..off + 4].try_into().unwrap());
    assert!((read_f32(&dyn_full, 0) - 2.5).abs() < 1e-5);
    assert!(read_f32(&dyn_full, 16 * 16 + 8) > read_f32(&dyn_dim, 16 * 16 + 8));
    assert!(read_f32(&dyn_full, 17 * 16) > read_f32(&dyn_dim, 17 * 16));

    let mat_cb = pack_caustics_material_param([0.4, 0.7, 0.9], 0.01, 0.005);
    assert!((read_f32(&mat_cb, 0) - 0.4).abs() < 1e-5);
    assert!((read_f32(&mat_cb, 12) - 0.01).abs() < 1e-5);
    assert!((read_f32(&mat_cb, 16) - 0.005).abs() < 1e-5);

    let game = Path::new(GAME_DIR);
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
    let buf = pack_ambient_param_array_multi(&zone, &eval, Mat4::IDENTITY, 1.0, true, 2, 12.0);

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
    assert_eq!(fb_type, 0, "final slot paramNum-1 must be global envSpaceType=0");

    let eval_in = zone.evaluate_at(12.0, Vec3::new(69.0 * 0.2, 0.0, 0.0));
    assert!(
        eval_in.ambient_scale > eval.ambient_scale + 0.5,
        "expected camera-in-OBB .envb blend to raise ambient_scale: base={} in={}",
        eval.ambient_scale,
        eval_in.ambient_scale
    );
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

    let game = Path::new(GAME_DIR);
    if !game.exists() {
        println!("Skipping SqPack part: game dir not present");
        return;
    }
    let mut assets = GameAssets::open(game).expect("open GameAssets");

    for path in BLUE_NOISE_PATHS {
        let bytes = assets.read_bytes(path).expect("read blue noise tex");
        let tex = Texture::from_existing(physis::Platform::Win32, &bytes)
            .expect("parse blue noise tex");
        assert_eq!(tex.width, 64, "expected 64x64 for {path}");
        assert_eq!(tex.height, 64, "expected 64x64 for {path}");
    }

    let bg_bytes = assets.read_bytes("shader/sm5/shpk/bg.shpk").expect("read bg.shpk");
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

    let cb = pack_common_parameter_scaled(1280.0, 720.0, 1.0, 0.75);
    let hs_cb = f32::from_le_bytes(cb[48..52].try_into().unwrap());
    let inv_cb = f32::from_le_bytes(cb[52..56].try_into().unwrap());
    assert!((hs_cb - 0.75).abs() < 1e-6);
    assert!((inv_cb - (1.0 / 0.75)).abs() < 1e-5);

    let game = Path::new(GAME_DIR);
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

    let game = Path::new(GAME_DIR);
    if !game.exists() {
        println!("Skipping SqPack part: game dir not present");
        return;
    }
    let mut assets = GameAssets::open(game).expect("open GameAssets");
    for path in DOF_SHCD_PATHS
        .into_iter()
        .chain([
            "shader/sm5/posteffect/VSSampling4.shcd",
            "shader/sm5/posteffect/VSSampling16.shcd",
            "shader/sm5/posteffect/DownScale2x2_Linear.shcd",
        ])
    {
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

    let game = Path::new(GAME_DIR);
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
        assert_eq!(&rgba[0..4], &[0, 0, 0, 255], "origin black mismatch in {path}");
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
fn camera_fov_helpers_and_projection() {
    use crate::renderer::camera::{Camera, RETAIL_DEFAULT_FOV_Y_RAD};
    use glam::Vec3;

    let mut cam = Camera::look_at(Vec3::new(1.0, 2.0, 3.0), Vec3::new(0.0, 1.5, -2.0));
    assert!((cam.fov_y_rad - RETAIL_DEFAULT_FOV_Y_RAD).abs() < 1e-6);
    assert!(cam.is_retail_default_fov());
    assert!((cam.fov_y_deg() - 44.6907).abs() < 1e-2);
    assert!((cam.hfov_deg() - 72.3160).abs() < 1e-2);

    cam.set_hfov_deg(10.0);
    assert!((cam.hfov_deg() - 50.0).abs() < 1e-3);

    cam.set_hfov_deg(200.0);
    assert!((cam.hfov_deg() - 120.0).abs() < 1e-3);

    cam.set_hfov_deg(90.0);
    assert!(!cam.is_retail_default_fov());
    assert!((cam.hfov_deg() - 90.0).abs() < 1e-3);
    let proj = cam.projection_matrix(16.0 / 9.0).to_cols_array();
    // At horizontal FOV = 90° and 16:9 aspect, proj[0] = f / (16/9) == 1 / tan(45°) == 1.0.
    assert!((proj[0] - 1.0).abs() < 1e-5);

    cam.reset_retail_fov();
    assert!((cam.fov_y_rad - RETAIL_DEFAULT_FOV_Y_RAD).abs() < 1e-6);
    assert!(cam.is_retail_default_fov());

    let target = cam.look_target(10.0);
    assert!(((target - cam.pos).length() - 10.0).abs() < 1e-4);
}

#[cfg(any(debug_assertions, feature = "debug-compare"))]
#[test]
fn debug_compare_camera_matrix_roundtrip() {
    use crate::debug_compare::ffxiv_sync::extract_camera_from_ffxiv_matrices;
    use crate::renderer::camera::Camera;
    use glam::Vec3;

    for test_hfov in [None, Some(90.0f32)] {
        let mut cam = Camera::look_at(Vec3::new(1.5, 3.2, 8.75), Vec3::new(-2.0, 1.8, -4.5));
        if let Some(hf) = test_hfov {
            cam.set_hfov_deg(hf);
        }
        let view = cam.view_matrix().to_cols_array();
        let proj = cam.projection_matrix(16.0 / 9.0).to_cols_array();

        let sample = extract_camera_from_ffxiv_matrices(view, proj, 16.0 / 9.0, 0.1, 1000.0, 0)
            .expect("extract camera from valid matrices");
        assert!((sample.pos - cam.pos).length() < 1e-4, "pos mismatch");
        assert!((sample.yaw - cam.yaw).abs() < 1e-4, "yaw mismatch");
        assert!((sample.pitch - cam.pitch).abs() < 1e-4, "pitch mismatch");
        assert!(
            (sample.fov_y_rad - cam.fov_y_rad).abs() < 1e-4,
            "fov mismatch"
        );
        assert!((sample.aspect - 16.0 / 9.0).abs() < 1e-4, "aspect mismatch");
        assert!(sample.roll_deg.abs() < 1e-3, "expected ~0 roll");
    }

    let cam = Camera::look_at(Vec3::new(1.5, 3.2, 8.75), Vec3::new(-2.0, 1.8, -4.5));
    let view = cam.view_matrix().to_cols_array();
    let proj = cam.projection_matrix(16.0 / 9.0).to_cols_array();
    assert!(extract_camera_from_ffxiv_matrices([0.0; 16], proj, 1.77, 0.1, 100.0, 0).is_none());
    let mut nan_view = view;
    nan_view[0] = f32::NAN;
    assert!(extract_camera_from_ffxiv_matrices(nan_view, proj, 1.77, 0.1, 100.0, 0).is_none());
    let mut ortho_proj = proj;
    ortho_proj[11] = 0.0;
    assert!(extract_camera_from_ffxiv_matrices(view, ortho_proj, 1.77, 0.1, 100.0, 0).is_none());

    // Live-captured FFXIV 7.58 Scene::Camera.ViewMatrix stores 0.0 in column 3 ([3,7,11,15]).
    let live_ffxiv_view: [f32; 16] = [
        0.6270, -0.2420, 0.7405, 0.0,
        0.0000, 0.9505, 0.3107, 0.0,
        -0.7790, -0.1948, 0.5959, 0.0,
        3.0748, -2.9869, 0.9180, 0.0,
    ];
    let live_ffxiv_proj: [f32; 16] = [
        1.3684, 0.0, 0.0, 0.0,
        0.0, 2.4328, 0.0, 0.0,
        0.0, 0.0, 0.0, -1.0,
        0.0, 0.0, 0.1, 0.0,
    ];
    let live = extract_camera_from_ffxiv_matrices(
        live_ffxiv_view,
        live_ffxiv_proj,
        16.0 / 9.0,
        0.1,
        1000.0,
        0,
    )
    .expect("extract camera from zero-padded FFXIV 4x3 ViewMatrix");
    let expected_pos = Vec3::new(-3.3305, 2.5539, 1.2665);
    assert!(
        (live.pos - expected_pos).length() < 1e-2,
        "live pos mismatch: {:?} vs {:?}",
        live.pos,
        expected_pos
    );
    assert!(
        (live.fov_y_rad - 0.78).abs() < 1e-3,
        "live fov mismatch: {}",
        live.fov_y_rad
    );
    assert!(
        (live.aspect - 16.0 / 9.0).abs() < 1e-2,
        "live aspect mismatch: {}",
        live.aspect
    );
}

#[cfg(any(debug_assertions, feature = "debug-compare"))]
#[test]
fn debug_compare_aob_matches_retail_758_exe() {
    use crate::debug_compare::ffxiv_sync::{
        FfxivResolvedRvas, resolve_cam_mgr_rva_from_pe_bytes, resolve_ffxiv_rvas_from_pe_bytes,
    };

    let exe_path = Path::new(GAME_DIR).join("ffxiv_dx11.exe");
    if !exe_path.exists() {
        println!("Skipping AOB test: {} not present", exe_path.display());
        return;
    }
    let bytes = std::fs::read(&exe_path).expect("read ffxiv_dx11.exe");
    let rva = resolve_cam_mgr_rva_from_pe_bytes(&bytes).expect("resolve 7.58 CameraManager RVA");
    assert_eq!(rva, 0x0290_bef8);
    let rvas = resolve_ffxiv_rvas_from_pe_bytes(&bytes).expect("resolve all 7.58 RVAs");
    println!("[test] 7.58 RVAs = {rvas:?}");
    assert_eq!(
        rvas,
        FfxivResolvedRvas {
            cam_mgr: 0x0290_bef8,
            framework: Some(0x0290_4928),
            housing_mgr: Some(0x02af_b680),
        }
    );
}

#[cfg(any(debug_assertions, feature = "debug-compare"))]
#[test]
fn debug_compare_state_decoding_and_capture_formatting() {
    use glam::Vec3;

    use crate::debug_compare::ffxiv_sync::decode_client_time_eorzea_hour;
    use crate::debug_compare::{format_compare_cli_args, format_debug_capture_filename};
    use crate::renderer::RenderOptions;
    use crate::renderer::camera::Camera;

    assert!((decode_client_time_eorzea_hour(67_500, 0, false) - 18.75).abs() < 1e-5);
    assert!((decode_client_time_eorzea_hour(10_000, 43_200, true) - 12.0).abs() < 1e-5);
    assert!((decode_client_time_eorzea_hour(86_400 + 3600, 0, false) - 1.0).abs() < 1e-5);

    let mut cam = Camera::look_at(Vec3::new(1.0, 2.0, 3.0), Vec3::new(1.0, 2.0, -7.0));
    cam.set_hfov_deg(90.0);
    let mut opts = RenderOptions {
        eorzea_hour: 18.75,
        light_level: 4, // UI brightness 1
        enable_housing_ssao: true,
        ..RenderOptions::default()
    };
    let cli = format_compare_cli_args(&cam, &opts);
    assert_eq!(
        cli,
        "--cam 1.000,2.000,3.000 --look 1.000,2.000,-7.000 --fov 90.00 --eorzea-time 18.75 --light-level 4"
    );
    let fname = format_debug_capture_filename(&cam, &opts, 123456);
    assert_eq!(fname, "shot-et1845-b1-ssao1-fov90.0-123456.png");

    opts.enable_housing_ssao = false;
    opts.eorzea_hour = 24.0;
    let fname_wrap = format_debug_capture_filename(&cam, &opts, 999);
    assert_eq!(fname_wrap, "shot-et0000-b1-ssao0-fov90.0-999.png");
    assert!(format_compare_cli_args(&cam, &opts).ends_with(" --no-housing-ssao"));
}

#[cfg(any(debug_assertions, feature = "debug-compare"))]
#[test]
fn debug_compare_ref_overlay_png_and_d3d11_smoke() {
    use std::io::BufWriter;

    use glam::Vec3;
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::Graphics::Direct3D::{
        D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0,
    };
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice,
    };

    use crate::debug_compare::format_camera_cli_args;
    use crate::debug_compare::ref_overlay::{RefOverlayPass, load_png_rgba8};
    use crate::renderer::camera::Camera;

    let mut cam = Camera::look_at(Vec3::new(1.0, 2.0, 3.0), Vec3::new(1.0, 2.0, -7.0));
    cam.set_hfov_deg(90.0);
    let cli = format_camera_cli_args(&cam);
    assert_eq!(
        cli,
        "--cam 1.000,2.000,3.000 --look 1.000,2.000,-7.000 --fov 90.00"
    );

    let tmp_path = std::env::temp_dir().join("mirage_prism_test_ref_overlay.png");
    {
        let f = std::fs::File::create(&tmp_path).expect("create temp png");
        let w = BufWriter::new(f);
        let mut enc = png::Encoder::new(w, 4, 4);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().expect("write png header");
        let rgb = [10u8, 20, 30].repeat(16);
        writer.write_image_data(&rgb).expect("write png pixels");
    }

    let (w, h, rgba) = load_png_rgba8(&tmp_path).expect("load_png_rgba8");
    let _ = std::fs::remove_file(&tmp_path);
    assert_eq!((w, h), (4, 4));
    assert_eq!(rgba.len(), 64);
    assert_eq!(&rgba[0..4], &[10, 20, 30, 255]);

    let levels = [D3D_FEATURE_LEVEL_11_0];
    let mut device = None;
    // SAFETY: levels and the writable device output remain live throughout the hardware device request.
    let hw_ok = unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&levels),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )
    };
    if hw_ok.is_err() {
        // SAFETY: The same feature level slice and device output remain available for the WARP fallback.
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )
            .expect("create WARP D3D11 device");
        }
    }
    let device = device.expect("D3D11 device");
    let mut pass = RefOverlayPass::new(&device).expect("compile RefOverlayPass shaders");
    assert!(!pass.has_ref());
    pass.set_ref_rgba8(&device, w, h, &rgba)
        .expect("upload ref RGBA8 texture");
    assert!(pass.has_ref());
    assert_eq!(pass.ref_dimensions(), Some((4, 4)));
}

#[test]
fn r20_sgb_default_stain_and_stain_colors() {
    use crate::scene::extract_sgb_default_stain;

    let dir = Path::new(GAME_DIR);
    if !dir.exists() {
        println!("Skipping: game dir missing");
        return;
    }
    let mut assets = GameAssets::open(dir).expect("open GameAssets");
    let cases = [
        ("bgcommon/hou/indoor/general/0829/asset/fun_b0_m0829.sgb", 27u8, (142u8, 88u8, 27u8)),
        ("bgcommon/hou/indoor/general/0702/asset/fun_b0_m0702.sgb", 23u8, (153u8, 110u8, 63u8)),
        ("bgcommon/hou/indoor/general/1238/asset/fun_b0_m1238.sgb", 61u8, (131u8, 176u8, 210u8)),
        ("bgcommon/hou/indoor/general/0776/asset/fun_b0_m0776.sgb", 56u8, (30u8, 42u8, 33u8)),
    ];
    for (sgb_path, expected_id, (r, g, b)) in cases {
        let bytes = assets.read_bytes(sgb_path).expect("read SGB");
        let got_id = extract_sgb_default_stain(&bytes);
        assert_eq!(got_id, expected_id, "DefaultStainIndex mismatch for {sgb_path}");
        let lin = assets.stain_rgb(got_id);
        let exp = [(r as f32 / 255.0).powi(2), (g as f32 / 255.0).powi(2), (b as f32 / 255.0).powi(2)];
        for ch in 0..3 {
            assert!(
                (lin[ch] - exp[ch]).abs() < 1e-3,
                "stain_rgb({got_id})[{ch}]={} != {}",
                lin[ch],
                exp[ch]
            );
        }
    }
    // Child SGB 0776a has no default stain (0), so it inherits parent 0776's 56.
    let child_bytes = assets
        .read_bytes("bgcommon/hou/indoor/general/0776/asset/fun_b0_m0776a.sgb")
        .expect("read child SGB 0776a");
    assert_eq!(extract_sgb_default_stain(&child_bytes), 0);

    // Explicitly dyed stain 51 (used on one Shoji Screen) matches ObjectStainTable (101, 130, 65).
    let lin51 = assets.stain_rgb(51);
    let exp51 = [
        (101.0f32 / 255.0).powi(2),
        (130.0f32 / 255.0).powi(2),
        (65.0f32 / 255.0).powi(2),
    ];
    for ch in 0..3 {
        assert!((lin51[ch] - exp51[ch]).abs() < 1e-3);
    }
}

#[test]
fn r20_waterfall_avfx_parse_and_fresnel() {
    use crate::assets::avfx::parse_avfx;
    use crate::renderer::eval_fresnel_params;

    let dir = Path::new(GAME_DIR);
    if !dir.exists() {
        println!("Skipping: game dir missing");
        return;
    }
    let mut assets = GameAssets::open(dir).expect("open GameAssets");
    let bytes = assets
        .read_bytes("bgcommon/hou/common/vfx_hou_ind1/eff/igene_0967_y1.avfx")
        .expect("read igene_0967_y1.avfx");
    let parsed = parse_avfx(&bytes);
    assert_eq!(
        parsed.particles.len(),
        15,
        "igene_0967_y1.avfx must keep all 15 particles including untextured Model Ptcl[1] & LightModel Ptcl[6]"
    );
    assert_eq!(parsed.particles[0].cull_mode, 0, "Ptcl[0] CulT=3 -> double-sided");
    assert_eq!(parsed.particles[2].cull_mode, 0, "Ptcl[2] CulT=3 -> double-sided");

    // Ptcl[10] (waterfall sheet) has Fresnel ColB.A=0.0, ColE.A>0 (or ColE default 1.0):
    // cb4[2] (edge_rgba, |N.V|=0) must get ColB, cb4[3] (center_rgba, |N.V|=1) must get ColE.
    let (edge, center, ctrl) = eval_fresnel_params(&parsed.particles[10], 0.0, true);
    assert_eq!(ctrl[1], 1.0);
    assert!(edge[3] < 0.01, "ColB.A=0 must map to edge cb4[2], got {}", edge[3]);
    assert!(center[3] > 0.9, "ColE.A=1 must map to center cb4[3], got {}", center[3]);
}

#[test]
fn r21_waterfall_simple_particles_and_retail_glare_shcds() {
    use crate::assets::avfx::parse_avfx;
    use crate::renderer::vfx::sim::EmitterPoolState;

    let dir = Path::new(GAME_DIR);
    if !dir.exists() {
        println!("Skipping: game dir missing");
        return;
    }
    let mut assets = GameAssets::open(dir).expect("open GameAssets");

    // 1. Retail bloom shaders used in PostEffectManager::RenderGlare
    for path in [
        "shader/sm5/posteffect/GaussBlur5x5_Linear.shcd",
        "shader/sm5/posteffect/DownScale2x2_Linear.shcd",
        "shader/sm5/posteffect/MergeTextures1.shcd",
    ] {
        let shcd_bytes = assets.read_bytes(path).unwrap();
        let prog = crate::assets::shcd::ShcdProgram::parse(path, &shcd_bytes).unwrap();
        assert_eq!(&prog.bytecode[0..4], b"DXBC", "invalid DXBC in {path}");
    }

    // 2. Waterfall Partition (`igene_1078f1.avfx`) simple-particle splash & bubbles (`bSCt=1`, `Smpl`)
    let wf_bytes = assets
        .read_bytes("bgcommon/hou/common/vfx_hou_ind1/eff/igene_1078f1.avfx")
        .expect("read igene_1078f1.avfx");
    let wf = parse_avfx(&wf_bytes);
    assert_eq!(wf.particles.len(), 5);

    let splash = &wf.particles[3];
    let s3 = splash
        .simple
        .as_ref()
        .expect("igene_1078f1 Ptcl[3] must parse Smpl");
    assert_eq!(s3.create_count, 40);
    assert!((s3.life_frames - 30.0).abs() < 1e-3);
    assert!((s3.eval_color(2.0)[3] - (140.0 / 255.0)).abs() < 1e-3);

    let bubbles = &wf.particles[4];
    let s4 = bubbles
        .simple
        .as_ref()
        .expect("igene_1078f1 Ptcl[4] must parse Smpl");
    assert_eq!(s4.create_count, 30);
    assert_eq!(s4.uv_cell_u, 8);
    assert_eq!(s4.uv_cell_v, 2);

    // 3. Modl.VEmt emitter vertices & Smpl.IJMN injection resolution
    assert_eq!(s3.inject_model_index, 2);
    assert_eq!(s3.inject_positions.len(), 7);
    assert_eq!(s4.inject_model_index, 2);
    assert_eq!(s4.inject_positions.len(), 7);
    for p in &s4.inject_positions {
        assert!((0.45..=0.52).contains(&p[1]), "unexpected VEmt y={}", p[1]);
        assert!((0.70..=0.80).contains(&p[2]), "unexpected VEmt z={}", p[2]);
    }

    let wp_bytes = assets
        .read_bytes("bgcommon/hou/common/vfx_hou_ind1/eff/igene_0967_y1.avfx")
        .expect("read igene_0967_y1.avfx");
    let wp = parse_avfx(&wp_bytes);
    let wp_smpl = wp
        .particles
        .iter()
        .filter_map(|p| p.simple.as_ref())
        .next()
        .expect("igene_0967_y1 must have Smpl particle");
    assert_eq!(wp_smpl.inject_model_index, 7);
    assert_eq!(wp_smpl.inject_positions.len(), 4);

    let pool = EmitterPoolState::new(splash, splash.count, 1337);
    assert!(!pool.is_persistent, "simple particle pool must not be persistent");
    assert!(
        pool.particles.len() >= 10,
        "pre-warmed splash pool must have active particles, got {}",
        pool.particles.len()
    );
    let max_spread = pool
        .particles
        .iter()
        .map(|p| p.pos_local.length())
        .fold(0.0f32, f32::max);
    assert!(
        max_spread > 0.05,
        "splash particles must spread across spawn area/velocity, got {max_spread}"
    );
}

#[test]
fn r22_furniture_lamp_self_shadow_exclusion() {
    use crate::renderer::should_exclude_self_shadow;
    use crate::scene::{Scene, TableCustomOptions};

    assert!(should_exclude_self_shadow(Some(0), Some(0)));
    assert!(!should_exclude_self_shadow(Some(0), Some(1)));
    assert!(!should_exclude_self_shadow(Some(0), None));
    assert!(!should_exclude_self_shadow(None, None));
    assert!(!should_exclude_self_shadow(None, Some(0)));

    let dir = Path::new(GAME_DIR);
    if !dir.exists() {
        println!("Skipping: game dir missing");
        return;
    }
    let mut assets = GameAssets::open(dir).expect("open GameAssets");
    let scene = Scene::build_table_only(&mut assets, Some(766), 0, &TableCustomOptions::default())
        .expect("build Jellyfish 766 scene");
    assert!(!scene.draw_items.is_empty());
    assert!(!scene.point_lights.is_empty());
    let light_owner = scene.point_lights[0].owner_furniture_id;
    assert_eq!(light_owner, Some(0));
    assert!(
        scene
            .draw_items
            .iter()
            .all(|d| d.owner_furniture_id == light_owner),
        "all Jellyfish sub-meshes must share owner_furniture_id with internal lamp light"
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

#[test]
#[expect(clippy::cognitive_complexity, reason = "remediation: split the AVFX texture/color fixtures during the domain test migration")]
fn avfx_apricot_tcct_tcat_and_jellyfish_waterfall_parse() {
    use crate::assets::avfx::{AvfxParticleKind, parse_avfx};
    use crate::renderer::vfx::{compute_particle_tint_rgba, windmill_quadrants};
    use crate::renderer::vfx::native_apricot::{
        APRICOT_KEY_COLOR2_AOP, APRICOT_KEY_COLOR2_COP, APRICOT_VAL_COLOR2_AOP_MAX,
        APRICOT_VAL_COLOR2_AOP_MIN, APRICOT_VAL_COLOR2_AOP_MUL, APRICOT_VAL_COLOR2_AOP_NONE,
        APRICOT_VAL_COLOR2_COP_ADD, APRICOT_VAL_COLOR2_COP_MAX, APRICOT_VAL_COLOR2_COP_MIN,
        APRICOT_VAL_COLOR2_COP_MUL, APRICOT_VAL_COLOR2_COP_NONE, APRICOT_VAL_COLOR2_COP_SUB,
        ApricotSceneRequest, ApricotShpkKind, build_apricot_scene_keys,
    };

    let expected_cop = [
        (0, APRICOT_VAL_COLOR2_COP_MUL),
        (1, APRICOT_VAL_COLOR2_COP_ADD),
        (2, APRICOT_VAL_COLOR2_COP_SUB),
        (3, APRICOT_VAL_COLOR2_COP_MAX),
        (4, APRICOT_VAL_COLOR2_COP_MIN),
        (5, APRICOT_VAL_COLOR2_COP_NONE),
    ];
    for (cop, val) in expected_cop {
        let req = ApricotSceneRequest {
            color2_en: true,
            color2_cop: cop,
            color2_aop: 0,
            ..ApricotSceneRequest::default()
        };
        let (ov, _) = build_apricot_scene_keys(ApricotShpkKind::Model, &req);
        assert!(ov.contains(&(APRICOT_KEY_COLOR2_COP, val)));
        assert!(ov.contains(&(APRICOT_KEY_COLOR2_AOP, APRICOT_VAL_COLOR2_AOP_MUL)));
    }
    let expected_aop = [
        (0, APRICOT_VAL_COLOR2_AOP_MUL),
        (1, APRICOT_VAL_COLOR2_AOP_MAX),
        (2, APRICOT_VAL_COLOR2_AOP_MIN),
        (3, APRICOT_VAL_COLOR2_AOP_NONE),
    ];
    for (aop, val) in expected_aop {
        let req = ApricotSceneRequest {
            color2_en: true,
            color2_cop: 5,
            color2_aop: aop,
            ..ApricotSceneRequest::default()
        };
        let (ov, _) = build_apricot_scene_keys(ApricotShpkKind::Model, &req);
        assert!(ov.contains(&(APRICOT_KEY_COLOR2_COP, APRICOT_VAL_COLOR2_COP_NONE)));
        assert!(ov.contains(&(APRICOT_KEY_COLOR2_AOP, val)));
    }

    for mirror in [false, true] {
        let quads = windmill_quadrants(mirror);
        assert_eq!(quads.len(), 4);
        let mut center_count = 0usize;
        let mut outer_corner_count = 0usize;
        for (p_fracs, uvs) in quads {
            for k in 0..4 {
                let (fx, fy) = p_fracs[k];
                if (fx, fy) == (0.0, 0.0) {
                    assert_eq!(uvs[k], (0.5, 0.5));
                    center_count += 1;
                } else if fx.abs() == 1.0 && fy.abs() == 1.0 {
                    assert_eq!(uvs[k], (-0.5, -0.5));
                    outer_corner_count += 1;
                }
            }
        }
        assert_eq!(center_count, 4);
        assert_eq!(outer_corner_count, 4);
    }

    let dir = Path::new(GAME_DIR);
    if !dir.exists() {
        println!("Skipping: game dir missing");
        return;
    }
    let mut assets = GameAssets::open(dir).expect("open GameAssets");

    let jf_bytes = assets
        .read_bytes("bgcommon/hou/common/vfx_hou_ind1/eff/igene_0710_u.avfx")
        .expect("read igene_0710_u.avfx");
    let jf = parse_avfx(&jf_bytes);
    let lm = &jf.particles[1];
    assert!(
        matches!(lm.kind, AvfxParticleKind::Model { is_light_model: true, .. }),
        "expected Jellyfish Ptcl[1] LightModel, got {:?}",
        lm.kind
    );
    assert_eq!(lm.rot_base_dir, 6);
    let wm = &jf.particles[2];
    assert_eq!(wm.kind, AvfxParticleKind::Windmill);
    assert!((wm.scale[0] - 3.0).abs() < 1e-2, "got scale[0]={}", wm.scale[0]);
    assert!((wm.scale[1] - 3.0).abs() < 1e-2, "got scale[1]={}", wm.scale[1]);
    assert_eq!(wm.count, 1);
    assert_eq!(wm.windmill_uv_type, 0);

    let wf_bytes = assets
        .read_bytes("bgcommon/hou/common/vfx_hou_ind1/eff/igene_1078f1.avfx")
        .expect("read igene_1078f1.avfx");
    let wf = parse_avfx(&wf_bytes);
    let wf_model = &wf.particles[2];
    assert!(
        matches!(wf_model.kind, AvfxParticleKind::Model { is_light_model: false, .. }),
        "expected Waterfall Ptcl[2] Model, got {:?}",
        wf_model.kind
    );
    assert!(wf_model.tc2.enabled);
    assert_eq!(wf_model.tc2.color_op, 5);
    assert_eq!(wf_model.tc2.alpha_op, 0);

    let bubbles = &wf.particles[4];
    let smpl = bubbles.simple.as_ref().expect("igene_1078f1 Ptcl[4] Smpl");
    let raw_a = smpl.eval_color(2.0)[3];
    assert!(raw_a < 0.10, "expected low Smpl alpha ~0.059, got {raw_a}");
    let tint = compute_particle_tint_rgba(bubbles, [1.0; 4], 2.0, 1.0, false);
    assert!(
        tint[3] > 0.20,
        "Col.SclA=5.0 must apply before clamp (raw_a={raw_a}, final_a={})",
        tint[3]
    );
}

#[test]
#[expect(clippy::cognitive_complexity, reason = "remediation: separate transform-controller scenarios during the SGB test migration")]
fn r18_sg_transform_controller_curves_and_modes() {
    use crate::scene::sgb_timeline::{SgTransformTimer, eval_sg_curve, sg_frames_to_sec};

    // Retail 30 fps frame-to-second conversion
    assert!((sg_frames_to_sec(90) - 3.0).abs() < 1e-6);
    assert!((sg_frames_to_sec(60) - 2.0).abs() < 1e-6);
    assert!((sg_frames_to_sec(1) - 0.033).abs() < 1e-6);

    // Retail easing curves 0..=3 (p = 3), forward and reverse halves
    for mode in 0..=3u8 {
        assert!((eval_sg_curve(mode, 0.0, false) - 0.0).abs() < 1e-6);
        assert!((eval_sg_curve(mode, 1.0, false) - 1.0).abs() < 1e-6);
        assert!((eval_sg_curve(mode, 0.0, true) - 0.0).abs() < 1e-6);
        assert!((eval_sg_curve(mode, 1.0, true) - 1.0).abs() < 1e-6);
    }
    assert!((eval_sg_curve(0, 0.25, false) - 0.25).abs() < 1e-6);
    assert!((eval_sg_curve(1, 0.25, false) - 0.0625).abs() < 1e-6);
    assert!((eval_sg_curve(1, 0.50, false) - 0.50).abs() < 1e-6);
    assert!((eval_sg_curve(1, 0.75, false) - 0.9375).abs() < 1e-6);
    assert!((eval_sg_curve(2, 0.50, false) - 0.125).abs() < 1e-6);
    assert!((eval_sg_curve(2, 0.50, true) - 0.875).abs() < 1e-6);
    assert!((eval_sg_curve(3, 0.50, false) - 0.875).abs() < 1e-6);
    assert!((eval_sg_curve(3, 0.50, true) - 0.125).abs() < 1e-6);

    // Ping-pong reverse midpoint with curve_mode 2 & 3 (retail EaseFn1 0x140794fb0)
    let ping_c2 = SgTransformTimer {
        target: [0.0, 1.0, 0.0],
        random_range: 0.0,
        period1_sec: 1.0,
        period2_sec: 0.0,
        curve_mode: 2,
        repeat_mode: 1,
    };
    assert!((ping_c2.eval_delta(0.5, true, 0)[1] - 0.125).abs() < 1e-5);
    assert!((ping_c2.eval_delta(1.5, true, 0)[1] - 0.875).abs() < 1e-5);
    let ping_c3 = SgTransformTimer {
        curve_mode: 3,
        ..ping_c2
    };
    assert!((ping_c3.eval_delta(0.5, true, 0)[1] - 0.875).abs() < 1e-5);
    assert!((ping_c3.eval_delta(1.5, true, 0)[1] - 0.125).abs() < 1e-5);

    // Repeat mode 0: Wrap (loop=true) & clamp (loop=false)
    let wrap = SgTransformTimer {
        target: [0.0, 2.0, 0.0],
        random_range: 0.0,
        period1_sec: 2.0,
        period2_sec: 0.0,
        curve_mode: 0,
        repeat_mode: 0,
    };
    assert!((wrap.eval_delta(1.0, true, 0)[1] - 1.0).abs() < 1e-5);
    assert!((wrap.eval_delta(2.5, true, 0)[1] - 0.5).abs() < 1e-5);
    assert!((wrap.eval_delta(3.0, false, 0)[1] - 2.0).abs() < 1e-5);

    // Repeat mode 1: Ping-Pong (0 -> V -> 0, full cycle = 2 * Period1)
    let ping = SgTransformTimer {
        target: [0.0, 0.1, 0.0],
        random_range: 0.0,
        period1_sec: 3.0,
        period2_sec: 0.0,
        curve_mode: 0,
        repeat_mode: 1,
    };
    assert!((ping.eval_delta(0.0, true, 0)[1] - 0.0).abs() < 1e-5);
    assert!((ping.eval_delta(1.5, true, 0)[1] - 0.05).abs() < 1e-5);
    assert!((ping.eval_delta(3.0, true, 0)[1] - 0.10).abs() < 1e-5);
    assert!((ping.eval_delta(4.5, true, 0)[1] - 0.05).abs() < 1e-5);
    assert!((ping.eval_delta(6.0, true, 0)[1] - 0.0).abs() < 1e-5);

    // Repeat mode 2: Symmetric Pendulum (0 -> +V -> 0 -> -V -> 0, full cycle = 4 * Period1)
    let pend = SgTransformTimer {
        target: [0.0, 1.0, 0.0],
        random_range: 0.0,
        period1_sec: 1.0,
        period2_sec: 0.0,
        curve_mode: 0,
        repeat_mode: 2,
    };
    assert!((pend.eval_delta(0.5, true, 0)[1] - 0.5).abs() < 1e-5);
    assert!((pend.eval_delta(1.0, true, 0)[1] - 1.0).abs() < 1e-5);
    assert!((pend.eval_delta(2.0, true, 0)[1] - 0.0).abs() < 1e-5);
    assert!((pend.eval_delta(3.0, true, 0)[1] + 1.0).abs() < 1e-5);
    assert!((pend.eval_delta(4.0, true, 0)[1] - 0.0).abs() < 1e-5);

    // Scale pendulum mirrors around 1.0 (1.0 -> 1.2 -> 1.0 -> 0.8 -> 1.0)
    let pend_scale = SgTransformTimer {
        target: [1.0, 1.2, 1.0],
        random_range: 0.0,
        period1_sec: 1.0,
        period2_sec: 0.0,
        curve_mode: 0,
        repeat_mode: 2,
    };
    assert!((pend_scale.eval_scale_mul(1.0, true, 0)[1] - 1.2).abs() < 1e-5);
    assert!((pend_scale.eval_scale_mul(3.0, true, 0)[1] - 0.8).abs() < 1e-5);

    // Deterministic random_range modulation across cycles & seeds
    let rand_timer = SgTransformTimer {
        target: [0.0, 1.0, 0.0],
        random_range: 0.5,
        period1_sec: 1.0,
        period2_sec: 0.0,
        curve_mode: 0,
        repeat_mode: 1,
    };
    let c0 = rand_timer.eval_delta(1.0, true, 42)[1];
    let c1 = rand_timer.eval_delta(3.0, true, 42)[1];
    let c0_repeat = rand_timer.eval_delta(1.0, true, 42)[1];
    assert!((c0 - c0_repeat).abs() < 1e-6, "random_range must be deterministic");
    assert!((0.5..=1.0).contains(&c0) && (0.5..=1.0).contains(&c1));
    assert!((c0 - c1).abs() > 1e-4, "distinct cycles should vary deterministically");
}

#[test]
#[expect(clippy::too_many_lines, reason = "remediation: separate synthetic controller scenarios during the SGB test migration")]
fn r18_sg_rotation_clock_color_and_movepath_synthetic() {
    use crate::scene::sgb_timeline::{
        BoolTrack, MovePathTrack, SgClockHand, SgColorController, SgColorTimer,
        SgRotationController, TmfcKeyframe, TmfcTrack,
    };
    use crate::scene::{AnimChainStep, AnimEvalContext, eval_anim_chain};
    use glam::{Mat4, Vec3};

    // SGRotationActionController (axis Y, 60 frames = 2s full revolution)
    let rot_y = SgRotationController {
        axis: 1,
        period_frames: 60.0,
        ramp_frames: 0.0,
    };
    let v_half = rot_y.eval_quat(1.0) * Vec3::Z;
    assert!((v_half - Vec3::NEG_Z).length() < 1e-4, "1.0s = 180 deg Y spin, got {v_half:?}");
    let rot_neg = SgRotationController {
        axis: 2,
        period_frames: -120.0,
        ramp_frames: 0.0,
    };
    let v_q = rot_neg.eval_quat(1.0) * Vec3::X;
    assert!((v_q - Vec3::NEG_Y).length() < 1e-4, "negative period reverses Z spin, got {v_q:?}");

    // SGClockActionController (clockwise -TAU around Z)
    let h3 = SgClockHand::Hour.eval_quat(3.0) * Vec3::Y;
    assert!((h3 - Vec3::X).length() < 1e-4, "3:00 hour hand -> +X, got {h3:?}");
    let h6 = SgClockHand::Hour.eval_quat(6.0) * Vec3::Y;
    assert!((h6 - Vec3::NEG_Y).length() < 1e-4, "6:00 hour hand -> -Y, got {h6:?}");
    let m15 = SgClockHand::Minute.eval_quat(12.25) * Vec3::Y;
    assert!((m15 - Vec3::X).length() < 1e-4, "12:15 minute hand -> +X, got {m15:?}");

    // SGColorActionController (color_mode ping-pong & scalar_mode)
    let color_ctrl = SgColorController {
        timer1: Some(SgColorTimer {
            color_mode: true,
            scalar_mode: false,
            start_linear: [0.0, 0.0, 1.0],
            end_linear: [1.0, 0.0, 0.0],
            start_scalar: 0.0,
            end_scalar: 1.0,
            period_sec: 2.0,
            curve_mode: 0,
            ping_pong: true,
        }),
        timer2: None,
    };
    let col0 = color_ctrl.eval_rgba_override(0.0).unwrap();
    let col1 = color_ctrl.eval_rgba_override(1.0).unwrap();
    let col2 = color_ctrl.eval_rgba_override(2.0).unwrap();
    assert!((col0[2] - 1.0).abs() < 1e-5 && col0[0].abs() < 1e-5);
    assert!((col1[0] - 0.5).abs() < 1e-5 && (col1[2] - 0.5).abs() < 1e-5);
    assert!((col2[0] - 1.0).abs() < 1e-5 && col2[2].abs() < 1e-5);

    // MovePathTrack Catmull-Rom loop + YAxisOnly rotation
    let mp = MovePathTrack {
        points: vec![
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(2.0, 0.0, 0.0),
            Vec3::new(2.0, 0.0, 2.0),
            Vec3::new(0.0, 0.0, 2.0),
        ],
        duration_sec: 4.0,
        loop_anim: true,
        reverse: false,
        rotation_mode: 2,
        vertical_swing_range: [0.0, 0.0],
        horizontal_swing_range: [0.0, 0.0],
        swing_move_speed_range: [0.0, 0.0],
        swing_rotation: [0.0, 0.0],
        swing_rotation_speed_range: [0.0, 0.0],
    };
    let (p0, _) = mp.eval(0.0, [0.0; 3], [0.0; 3]);
    let (p1, q1) = mp.eval(1.0, [0.0; 3], [0.0; 3]);
    let (p2, _) = mp.eval(2.0, [0.0; 3], [0.0; 3]);
    assert!((p0 - Vec3::new(0.0, 0.0, 0.0)).length() < 1e-3);
    assert!((p1 - Vec3::new(2.0, 0.0, 0.0)).length() < 1e-3);
    assert!((p2 - Vec3::new(2.0, 0.0, 2.0)).length() < 1e-3);
    assert!((q1 * Vec3::Z).y.abs() < 1e-5, "YAxisOnly must stay horizontal");

    // TMFC Hermite vs Linear vs Step, channel_mask, negative/wrap keys, start_sec fallback
    let mut tmfc = TmfcTrack {
        start_sec: 1.0,
        duration_sec: 2.0,
        loop_anim: true,
        channel_mask: 0x02, // rot only!
        ..Default::default()
    };
    tmfc.pos[0] = vec![
        TmfcKeyframe {
            interp: 1,
            time_sec: 0.0,
            value: 99.0,
            in_tangent: 0.0,
            out_tangent: 0.0,
        },
        TmfcKeyframe {
            interp: 1,
            time_sec: 2.0,
            value: 199.0,
            in_tangent: 0.0,
            out_tangent: 0.0,
        },
    ];
    tmfc.rot_deg[1] = vec![
        TmfcKeyframe {
            interp: 0,
            time_sec: 0.0,
            value: 0.0,
            in_tangent: 0.0,
            out_tangent: 180.0,
        },
        TmfcKeyframe {
            interp: 2,
            time_sec: 1.0,
            value: 90.0,
            in_tangent: 0.0,
            out_tangent: 0.0,
        },
        TmfcKeyframe {
            interp: 1,
            time_sec: 2.0,
            value: 180.0,
            in_tangent: 0.0,
            out_tangent: 0.0,
        },
    ];
    // Before start_sec: fallback unchanged
    let (fp, fr, _) = tmfc.eval(0.5, [1.0, 2.0, 3.0], [0.0, 0.25, 0.0], [1.0; 3]);
    assert_eq!(fp, [1.0, 2.0, 3.0]);
    assert!((fr[1] - 0.25).abs() < 1e-6);
    // At t=1.5 (local t=0.5): Hermite overshoot above linear 45 deg, pos masked off!
    let (ep, er, _) = tmfc.eval(1.5, [1.0, 2.0, 3.0], [0.0; 3], [1.0; 3]);
    assert_eq!(ep, [1.0, 2.0, 3.0], "channel_mask=0x02 must ignore TMFC pos");
    assert!(
        er[1].to_degrees() > 55.0,
        "Hermite out_tangent=180 should arch above linear 45 deg, got {}",
        er[1].to_degrees()
    );
    // At t=2.5 (local t=1.5): Step hold keeps 90 deg until t=2.0
    let (_, er_step, _) = tmfc.eval(2.5, [0.0; 3], [0.0; 3], [1.0; 3]);
    assert!((er_step[1].to_degrees() - 90.0).abs() < 1e-4);

    // Parent-child visibility AND + base_visible=false with C019 turning true
    let parent_step = AnimChainStep {
        base_pos: [0.0; 3],
        base_rot: [0.0; 3],
        base_scale: [1.0; 3],
        base_visible: true,
        tmfc_tracks: Vec::new(),
        transform_ctrl: None,
        rotation_ctrl: None,
        clock_hand: None,
        color_ctrl: None,
        move_path: None,
        emissive: None,
        light_active: None,
        visibility: Some(BoolTrack {
            duration_sec: 4.0,
            loop_anim: false,
            keys: vec![(0.0, true), (2.0, false)],
        }),
        vfx_active: None,
    };
    let child_step = AnimChainStep {
        base_pos: [0.0; 3],
        base_rot: [0.0; 3],
        base_scale: [1.0; 3],
        base_visible: false,
        tmfc_tracks: Vec::new(),
        transform_ctrl: None,
        rotation_ctrl: None,
        clock_hand: None,
        color_ctrl: None,
        move_path: None,
        emissive: None,
        light_active: None,
        visibility: Some(BoolTrack {
            duration_sec: 4.0,
            loop_anim: false,
            keys: vec![(1.0, true)],
        }),
        vfx_active: None,
    };
    let chain = [parent_step, child_step];
    let ev0 = eval_anim_chain(Mat4::IDENTITY, &chain, AnimEvalContext { time_sec: 0.0, ..Default::default() }, true, true, true);
    let ev1 = eval_anim_chain(Mat4::IDENTITY, &chain, AnimEvalContext { time_sec: 1.5, ..Default::default() }, true, true, true);
    let ev2 = eval_anim_chain(Mat4::IDENTITY, &chain, AnimEvalContext { time_sec: 2.5, ..Default::default() }, true, true, true);
    assert!(!ev0.visible, "child starts base_visible=false before key at 1.0s");
    assert!(ev1.visible, "both parent and child are visible at 1.5s");
    assert!(!ev2.visible, "parent hidden at 2.5s must hide child even though child is true");
}

#[test]
#[expect(clippy::too_many_lines, clippy::cognitive_complexity, reason = "remediation: separate retail furniture fixtures into individual SGB regression tests")]
fn r18_real_housing_animations_sqpack() {
    use crate::scene::sgb_timeline::{SgClockHand, evaluate_sgb_timelines};
    use crate::scene::{AnimEvalContext, Scene, TableCustomOptions, eval_anim_chain};

    let game = Path::new(GAME_DIR);
    if !game.exists() {
        println!("Skipping test: game dir not present");
        return;
    }
    let mut assets = GameAssets::open(game).expect("open GameAssets");

    // 1. Jellyfish Lamp (cat=766, fun_b0_m0710.sgb -> fun_b0_m0710a.sgb + igene_0710_u.avfx)
    let m0710 = assets
        .read_bytes("bgcommon/hou/indoor/general/0710/asset/fun_b0_m0710.sgb")
        .unwrap();
    let tl_710 = evaluate_sgb_timelines(&m0710, 0);
    let outer_ctrl = tl_710
        .tracks
        .get(&1)
        .and_then(|t| t.transform_ctrl)
        .expect("expected CTRL_5 on id=1 in fun_b0_m0710.sgb");
    assert!(outer_ctrl.loop_anim);
    let tr = outer_ctrl.translation.expect("expected translation timer");
    assert!((tr.target[1] - 0.1).abs() < 1e-4);
    assert!((tr.period1_sec - 3.0).abs() < 1e-4);
    assert_eq!(tr.repeat_mode, 1);
    assert!(
        tl_710.tracks.get(&2).and_then(|t| t.transform_ctrl).is_none(),
        "point light id=2 must not be targeted by outer CTRL_5"
    );

    let m0710a = assets
        .read_bytes("bgcommon/hou/indoor/general/0710/asset/fun_b0_m0710a.sgb")
        .unwrap();
    let tl_710a = evaluate_sgb_timelines(&m0710a, 0);
    let inner_ctrl = tl_710a
        .tracks
        .get(&2)
        .and_then(|t| t.transform_ctrl)
        .expect("expected CTRL_5 on id=2 in fun_b0_m0710a.sgb");
    let sc = inner_ctrl.scale.expect("expected scale timer on tentacles");
    assert!((sc.target[1] - 1.2).abs() < 1e-4);
    assert!((sc.period1_sec - 2.0).abs() < 1e-4);
    assert_eq!(sc.repeat_mode, 1);

    // Full Scene::build_table_only for Jellyfish Lamp (cat=766)
    let jf_scene = Scene::build_table_only(&mut assets, Some(766), 0, &TableCustomOptions::default())
        .expect("build Jellyfish Lamp scene");
    let bell = jf_scene
        .draw_items
        .iter()
        .find(|d| d.mdl_path.contains("fun_b0_m0710a.mdl"))
        .expect("bell draw item");
    let tentacles = jf_scene
        .draw_items
        .iter()
        .find(|d| d.mdl_path.contains("fun_b0_m0710b.mdl"))
        .expect("tentacles draw item");
    let jf_vfx = jf_scene
        .vfx_instances
        .iter()
        .find(|v| v.asset_path.contains("igene_0710_u.avfx"))
        .expect("jellyfish VFX instance");
    assert!(!bell.anim_chain.is_empty());
    assert!(!tentacles.anim_chain.is_empty());
    assert!(!jf_vfx.anim_chain.is_empty(), "jellyfish VFX must inherit outer bob chain");

    let bell_t0 = eval_anim_chain(bell.root_world, &bell.anim_chain, AnimEvalContext { time_sec: 0.0, ..Default::default() }, true, true, true);
    let bell_t3 = eval_anim_chain(bell.root_world, &bell.anim_chain, AnimEvalContext { time_sec: 3.0, ..Default::default() }, true, true, true);
    let bell_t6 = eval_anim_chain(bell.root_world, &bell.anim_chain, AnimEvalContext { time_sec: 6.0, ..Default::default() }, true, true, true);
    assert!((bell_t0.world.w_axis.y - 0.60).abs() < 1e-3);
    assert!((bell_t3.world.w_axis.y - 0.70).abs() < 1e-3);
    assert!((bell_t6.world.w_axis.y - 0.60).abs() < 1e-3);

    let tent_t0 = eval_anim_chain(tentacles.root_world, &tentacles.anim_chain, AnimEvalContext { time_sec: 0.0, ..Default::default() }, true, true, true);
    let tent_t2 = eval_anim_chain(tentacles.root_world, &tentacles.anim_chain, AnimEvalContext { time_sec: 2.0, ..Default::default() }, true, true, true);
    let tent_t4 = eval_anim_chain(tentacles.root_world, &tentacles.anim_chain, AnimEvalContext { time_sec: 4.0, ..Default::default() }, true, true, true);
    assert!((tent_t0.world.y_axis.truncate().length() - 1.0).abs() < 1e-3);
    assert!((tent_t2.world.y_axis.truncate().length() - 1.2).abs() < 1e-3);
    assert!((tent_t4.world.y_axis.truncate().length() - 1.0).abs() < 1e-3);

    let vfx_t0 = eval_anim_chain(jf_vfx.root_world, &jf_vfx.anim_chain, AnimEvalContext { time_sec: 0.0, ..Default::default() }, true, true, true);
    let vfx_t3 = eval_anim_chain(jf_vfx.root_world, &jf_vfx.anim_chain, AnimEvalContext { time_sec: 3.0, ..Default::default() }, true, true, true);
    assert!(((vfx_t3.world.w_axis.y - vfx_t0.world.w_axis.y) - 0.10).abs() < 1e-3);

    // Root-only --sgb-state must not clobber child SGB auto-play animations
    let jf_state1 = Scene::build_table_only(
        &mut assets,
        Some(766),
        0,
        &TableCustomOptions {
            sgb_state: 1,
            ..Default::default()
        },
    )
    .expect("build Jellyfish Lamp state=1");
    let tent_s1 = jf_state1
        .draw_items
        .iter()
        .find(|d| d.mdl_path.contains("fun_b0_m0710b.mdl"))
        .expect("tentacles in state=1");
    assert!(
        tent_s1.anim_chain.iter().any(|s| s.transform_ctrl.is_some()),
        "child SGB CTRL_5 must remain active when root uses --sgb-state 1"
    );

    // 2. SGRotationActionController (Summoning Bell fun_b0_m0022.sgb & Crystal Bell fun_b0_m0370.sgb)
    for path in [
        "bgcommon/hou/indoor/general/0022/asset/fun_b0_m0022.sgb",
        "bgcommon/hou/indoor/general/0370/asset/fun_b0_m0370.sgb",
    ] {
        let bytes = assets.read_bytes(path).unwrap();
        let tl = evaluate_sgb_timelines(&bytes, 0);
        let rc = tl
            .tracks
            .values()
            .find_map(|n| n.rotation_ctrl)
            .unwrap_or_else(|| panic!("expected SGRotationController in {path}"));
        assert!(rc.period_frames.abs() > 1.0);
        let q0 = rc.eval_quat(0.0);
        let q1 = rc.eval_quat(1.0);
        assert!(q0.angle_between(q1) > 0.05, "expected rotation over 1s in {path}");
    }

    // 3. SGClockActionController (Korpokkur Chronometer fun_b0_m1197 & Rousing Chronometer fun_b0_m1176)
    for path in [
        "bgcommon/hou/indoor/general/1197/asset/fun_b0_m1197.sgb",
        "bgcommon/hou/indoor/general/1176/asset/fun_b0_m1176.sgb",
    ] {
        let bytes = assets.read_bytes(path).unwrap();
        let tl = evaluate_sgb_timelines(&bytes, 0);
        let has_hour = tl.tracks.values().any(|n| n.clock_hand == Some(SgClockHand::Hour));
        let has_min = tl.tracks.values().any(|n| n.clock_hand == Some(SgClockHand::Minute));
        assert!(has_hour && has_min, "expected Hour+Minute clock hands in {path}");
    }

    // 4. SGColorActionController & dual-controller coexistence (fun_b0_m0446 & fun_b0_m0705)
    let m0446 = assets
        .read_bytes("bgcommon/hou/indoor/general/0446/asset/fun_b0_m0446.sgb")
        .unwrap();
    let tl_446 = evaluate_sgb_timelines(&m0446, 0);
    let col_446 = tl_446
        .tracks
        .values()
        .find_map(|n| n.color_ctrl)
        .expect("expected SGColorController in fun_b0_m0446.sgb");
    let c0 = col_446.eval_rgba_override(0.0).expect("color at t=0");
    let c3 = col_446.eval_rgba_override(3.0).expect("color at t=3");
    assert!(
        (c0[0] - c3[0]).abs() + (c0[1] - c3[1]).abs() + (c0[2] - c3[2]).abs() > 1e-3,
        "expected SGColorController color change over time in fun_b0_m0446"
    );

    let m0705 = assets
        .read_bytes("bgcommon/hou/indoor/general/0705/asset/fun_b0_m0705.sgb")
        .unwrap();
    let tl_705 = evaluate_sgb_timelines(&m0705, 0);
    assert!(
        tl_705.tracks.values().any(|n| n.color_ctrl.is_some()),
        "expected ActionController2 (CTRL_6) in fun_b0_m0705.sgb"
    );
    assert!(
        tl_705.tracks.values().any(|n| n.transform_ctrl.is_some()),
        "expected ActionController1 (CTRL_5) coexisting with CTRL_6 in fun_b0_m0705.sgb"
    );

    // Linear HDR intensity (not squared) + dual timer1 (BgPart) / timer2 (Light) on Illuminated Tree
    if let Some(m0269b) =
        assets.try_read_bytes("bgcommon/hou/outdoor/general/0269/asset/gar_b0_m0269b.sgb")
    {
        let tl_269 = evaluate_sgb_timelines(&m0269b, 0);
        let col_269 = tl_269
            .tracks
            .values()
            .find_map(|n| n.color_ctrl)
            .expect("expected SGColorController in gar_b0_m0269b.sgb");
        let t1 = col_269.timer1.expect("expected timer1 (BgPart)");
        let t2 = col_269.timer2.expect("expected timer2 (Light)");
        let max_t1 = t1.end_linear[0].max(t1.end_linear[1]).max(t1.end_linear[2]);
        let max_t2 = t2.end_linear[0].max(t2.end_linear[1]).max(t2.end_linear[2]);
        assert!(
            max_t1 <= 3.1 && max_t2 <= 6.1 && max_t2 > max_t1,
            "HDR intensity must be linear (t1<=3, t2<=6), got max_t1={max_t1}, max_t2={max_t2}"
        );
    }

    // 5. TMFC channel_mask=2 (Shishi-odoshi fun_b0_m0698), wraparound duration (fsh_sm_m0040),
    //    Marimo Lamp VFX inheritance (fun_b0_m0776), and Aquarium MovePathTrack (fun_b0_m0456)
    let m0698 = assets
        .read_bytes("bgcommon/hou/indoor/general/0698/asset/fun_b0_m0698.sgb")
        .unwrap();
    let tl_698 = evaluate_sgb_timelines(&m0698, 0);
    let rot_only = tl_698
        .tracks
        .values()
        .flat_map(|n| n.tmfc_tracks.iter())
        .find(|t| t.channel_mask == 0x02)
        .expect("expected placement=2 rot-only TMFC in fun_b0_m0698.sgb");
    let fallback_pos = [0.123, 0.456, 0.789];
    let (eval_p, _, _) = rot_only.eval(1.0, fallback_pos, [0.0; 3], [1.0; 3]);
    assert_eq!(eval_p, fallback_pos, "rot-only TMFC must preserve fallback position");

    let m0040 = assets
        .read_bytes("bgcommon/hou/indoor/gyo/sm/0040/asset/fsh_sm_m0040.sgb")
        .unwrap();
    let tl_40 = evaluate_sgb_timelines(&m0040, 0);
    let fish_tmfc = tl_40
        .tracks
        .values()
        .find_map(|n| n.tmfc.as_ref())
        .expect("expected TMFC track in fsh_sm_m0040.sgb");
    assert!(
        fish_tmfc.duration_sec > 0.5 && fish_tmfc.duration_sec <= 6.5,
        "wraparound keys must not inflate loop duration, got {}",
        fish_tmfc.duration_sec
    );

    if let Some((&marimo_cat, _)) = assets
        .furniture
        .iter()
        .find(|(_, e)| e.model_key == 776)
    {
        let marimo_scene = Scene::build_table_only(
            &mut assets,
            Some(marimo_cat),
            0,
            &TableCustomOptions::default(),
        )
        .expect("build Marimo Lamp");
        let marimo_vfx = marimo_scene
            .vfx_instances
            .iter()
            .find(|v| v.asset_path.contains("igene_0776"))
            .expect("Marimo Lamp VFX instance");
        assert!(
            !marimo_vfx.anim_chain.is_empty(),
            "Marimo Lamp VFX must inherit TMFC anim_chain"
        );
    }

    if let Some((&aq_cat, _)) = assets
        .furniture
        .iter()
        .find(|(_, e)| e.model_key == 456)
    {
        let aq_scene = Scene::build_table_only(
            &mut assets,
            Some(aq_cat),
            0,
            &TableCustomOptions {
                aquarium_fish: vec![2],
                aquarium_trim: 1,
                aquarium_water: 1,
                ..Default::default()
            },
        )
        .expect("build Tier 4 Aquarium");
        let fish_item = aq_scene
            .draw_items
            .iter()
            .find(|d| d.anim_chain.iter().any(|s| s.move_path.is_some()))
            .expect("expected Aquarium fish DrawItem with MovePathTrack");
        let p0 = eval_anim_chain(fish_item.root_world, &fish_item.anim_chain, AnimEvalContext { time_sec: 0.0, ..Default::default() }, true, true, true).world.w_axis.truncate();
        let p5 = eval_anim_chain(fish_item.root_world, &fish_item.anim_chain, AnimEvalContext { time_sec: 5.0, ..Default::default() }, true, true, true).world.w_axis.truncate();
        assert!(
            p0.distance(p5) > 0.2,
            "expected Aquarium fish to swim along MovePathTrack over 5s: p0={p0:?}, p5={p5:?}"
        );
    }
}
