use std::collections::HashSet;
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::assets::GameAssets;
use crate::assets::mdl::RawMdl;
use crate::assets::mtrl::MtrlFile;
use crate::assets::shpk::{PASS_G_OPAQUE, ShpkPackage};
use crate::assets::spm::build_shader_type_table;
use crate::db::load_estate;
use crate::scene::{Scene, resolve_mdl_material_path};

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
    let scene = Scene::build_estate(&mut assets, Some(db), 34_000_003, false, None)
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
    let scene = Scene::build_estate(&mut assets, Some(db), 34_000_003, false, None).unwrap();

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
    let scene = Scene::build_estate(&mut assets, Some(db), 34_000_003, false, None).unwrap();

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
    let scene = Scene::build_table_only(&mut assets, Some(1534), 0)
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
                && matches!(p.kind, crate::assets::avfx::AvfxParticleKind::Model { model_index: 8 })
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
                && matches!(p.kind, crate::assets::avfx::AvfxParticleKind::Model { model_index: 9 })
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
    let scene = Scene::build_estate(&mut assets, Some(db), 34_000_003, false, None).unwrap();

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
    let scene = Scene::build_estate(&mut assets, Some(db), 34_000_003, false, None)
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
        world_scale: 1.0,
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
        is_chandelier: false,
        texture_path: None,
        follows_directional_light: true,
        ssao_omnishadows: false,
        plane_extents: [0.7, 1.0],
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
    let amb_bytes =
        pack_ambient_param_array(&env, &night, Mat4::IDENTITY, light_level_scale(5), true);
    let prefix: &[[f32; 4]] = bytemuck::cast_slice(&amb_bytes[..256]);
    assert!((prefix[8][0] - 0.002).abs() < 1e-6);
    assert!((prefix[8][1] - 1.10).abs() < 1e-5);
    assert!((prefix[8][2] - 0.01).abs() < 1e-6);

    let norm_r = prefix[4][3].abs() + Vec3::new(prefix[4][0], prefix[4][1], prefix[4][2]).length();
    assert!(norm_r <= 1.0001, "normalized R SH L1+L0={norm_r}");
    assert!(prefix[7][3] >= 1.0);
    let expected_r_l0 = night.amb_sh_r[3] * night.ambient_scale.powi(2) * 0.886_227;
    assert!((prefix[4][3] * prefix[7][3] - expected_r_l0).abs() < 1e-4);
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
