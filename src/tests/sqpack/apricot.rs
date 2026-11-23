use crate::assets::GameAssets;
use crate::assets::shpk::ShpkPackage;
use crate::scene::Scene;
use crate::scene::TableCustomOptions;
use crate::tests::fixtures::game_dir;

#[test]
fn r16_apricot_scene_key_selector_matrix() {
    use crate::renderer::vfx::native_apricot::{
        APRICOT_PASS_0, APRICOT_SHPK_PATHS, ApricotSceneRequest, ApricotShpkKind,
        build_apricot_scene_keys,
    };

    let game = game_dir();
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

    let has_ps_cb =
        |pkg: &ShpkPackage, kind: ApricotShpkKind, req: ApricotSceneRequest, id: u32| {
            let (ov, hard) = build_apricot_scene_keys(kind, &req);
            let pass = pkg
                .select_pass_weighted(&ov, &hard, APRICOT_PASS_0)
                .expect("select pass");
            pkg.pixel_shaders[pass.ps_index as usize]
                .cbs
                .iter()
                .any(|c| c.id == id)
        };
    let has_ps_tex =
        |pkg: &ShpkPackage, kind: ApricotShpkKind, req: ApricotSceneRequest, id: u32| {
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
    assert!(has_ps_tex(
        &model,
        ApricotShpkKind::Model,
        req_refract,
        0x77B7_4A36
    ));
    assert!(has_ps_cb(
        &model,
        ApricotShpkKind::Model,
        req_refract,
        0x1FEB_F18F
    ));

    // Model + color1 + soft_particle -> g_SamplerDepth + g_PS_ViewProjectionInverseMatrix
    let req_soft = ApricotSceneRequest {
        color1_en: true,
        soft_particle: true,
        ..Default::default()
    };
    assert!(has_ps_tex(
        &model,
        ApricotShpkKind::Model,
        req_soft,
        0x2C8F_F4B0
    ));
    assert!(has_ps_cb(
        &model,
        ApricotShpkKind::Model,
        req_soft,
        0xAC2A_66C9
    ));

    // Model + 2 point lights -> g_PS_ModelLightParameters
    let req_pt = ApricotSceneRequest {
        point_light_count: 2,
        ..Default::default()
    };
    assert!(has_ps_cb(
        &model,
        ApricotShpkKind::Model,
        req_pt,
        0x988D_1ABE
    ));

    // Model + color1 + color2 + distortion -> Color1, Color2, Distortion
    let req_multi = ApricotSceneRequest {
        color1_en: true,
        color2_en: true,
        dist_en: true,
        dist_t1: true,
        ..Default::default()
    };
    assert!(has_ps_tex(
        &model,
        ApricotShpkKind::Model,
        req_multi,
        0x77B7_4A36
    ));
    assert!(has_ps_tex(
        &model,
        ApricotShpkKind::Model,
        req_multi,
        0xEEBE_1B8C
    ));
    assert!(has_ps_tex(
        &model,
        ApricotShpkKind::Model,
        req_multi,
        0xD703_3544
    ));

    // Powder + color1 + color2alpha -> Color1
    let req_powder = ApricotSceneRequest {
        color1_en: true,
        color1_c2a: true,
        ..Default::default()
    };
    assert!(has_ps_tex(
        &powder,
        ApricotShpkKind::Powder,
        req_powder,
        0x77B7_4A36
    ));

    // Shape + color1 + dist + uv_scale_1000 -> Color1 & Distortion
    let req_shape = ApricotSceneRequest {
        color1_en: true,
        dist_en: true,
        dist_t1: true,
        uv_scale_1000: true,
        ..Default::default()
    };
    assert!(has_ps_tex(
        &shape,
        ApricotShpkKind::Shape,
        req_shape,
        0x77B7_4A36
    ));
    assert!(has_ps_tex(
        &shape,
        ApricotShpkKind::Shape,
        req_shape,
        0xD703_3544
    ));

    // LightModel + color1 -> Color1
    let req_lm = ApricotSceneRequest {
        color1_en: true,
        ..Default::default()
    };
    assert!(has_ps_tex(
        &light_model,
        ApricotShpkKind::LightModel,
        req_lm,
        0x77B7_4A36
    ));
}

#[test]
fn r16_apricot_decal_shpk_load() {
    use crate::renderer::dxbc_ps_output_count;
    use crate::renderer::vfx::native_apricot::{
        APRICOT_DECAL_SHPK_PATHS, APRICOT_PASS_0, ApricotSceneRequest, ApricotShpkKind,
        build_apricot_scene_keys,
    };

    let game = game_dir();
    if !game.exists() {
        println!("Skipping test: game dir not present");
        return;
    }
    let mut assets = GameAssets::open(game).expect("open GameAssets");

    let d_bytes = assets.read_bytes(APRICOT_DECAL_SHPK_PATHS[0]).unwrap();
    let d_pkg = ShpkPackage::parse(APRICOT_DECAL_SHPK_PATHS[0], &d_bytes).unwrap();
    let (ov, hard) =
        build_apricot_scene_keys(ApricotShpkKind::Decal, &ApricotSceneRequest::default());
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
    let (ov_gb, hard_gb) = build_apricot_scene_keys(
        ApricotShpkKind::GBufferDecal,
        &ApricotSceneRequest::default(),
    );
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

    let game = game_dir();
    if !game.exists() {
        println!("Skipping SqPack part: game dir not present");
        return;
    }
    let mut assets = GameAssets::open(game).expect("open GameAssets");

    let rib_scene =
        Scene::build_table_only(&mut assets, Some(1417), 0, &TableCustomOptions::default())
            .expect("build ribbon catalog 1417");
    let mut found_poly = false;
    for vfx in &rib_scene.vfx_instances {
        let b = assets.read_bytes(&vfx.asset_path).unwrap();
        let p = parse_avfx(&b);
        if p.particles
            .iter()
            .any(|pt| pt.kind == AvfxParticleKind::Polyline)
        {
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
    assert!(
        !laser_scene.vfx_instances.is_empty(),
        "expected VFX in catalog 460"
    );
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
    assert!(
        parsed_named >= 3,
        "expected >= 3 named R17 sample .avfx assets in SqPack"
    );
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

    assert_eq!(
        bucket_from_avfx_layer(12),
        ApricotRenderBucket::Pass13PostTonemap
    );
    assert_eq!(
        bucket_from_avfx_layer(8),
        ApricotRenderBucket::Pass15Overlay
    );
    assert_eq!(
        pack_apricot_ps_parameters(0.15, 0.25, 0.6, 1.5),
        [0.15, 0.25, 0.6, 1.5]
    );

    let game = game_dir();
    if !game.exists() {
        println!("Skipping SqPack part: game dir not present");
        return;
    }
    let mut assets = GameAssets::open(game).expect("open GameAssets");

    let tn_scene =
        Scene::build_table_only(&mut assets, Some(111), 0, &TableCustomOptions::default())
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
    assert!(
        saw_tn && saw_tr,
        "expected TN and TR channels on catalog 111"
    );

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
