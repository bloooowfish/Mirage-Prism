use super::{decode_tag, links::*, parse_emit_chunk};
use crate::assets::GameAssets;

fn chunks(bytes: &[u8]) -> Vec<(String, &[u8])> {
    let mut cursor = bytes;
    let mut out = Vec::new();
    while cursor.len() >= 8 {
        let tag = decode_tag(&cursor[..4]);
        let size = u32::from_le_bytes(cursor[4..8].try_into().unwrap()) as usize;
        out.push((tag, &cursor[8..8 + size]));
        cursor = &cursor[8 + size.next_multiple_of(4)..];
    }
    out
}

fn read_effect(name: &str) -> Vec<u8> {
    let mut assets =
        GameAssets::open(crate::tests::core_fixtures::game_dir()).expect("open SqPack");
    ["ind1", "ind2"]
        .into_iter()
        .find_map(|dir| {
            assets.try_read_bytes(&format!(
                "bgcommon/hou/common/vfx_hou_{dir}/eff/{name}.avfx"
            ))
        })
        .unwrap_or_else(|| panic!("missing retail AVFX {name}"))
}

impl crate::tests::logic::core_regressions::AvfxLinks {
    pub(crate) fn normalize_independent_and_cumulative_link_tables() {
        let mut first = vec![0; 312];
        first[..4].copy_from_slice(b"bnEb");
        first[4] = 4;
        first[12..16].copy_from_slice(b"BtgT");
        first[16] = 4;
        first[20] = 7;
        let mut second = first.clone();
        second[8] = 1;
        second[20] = 5;
        let sum = [first.clone(), second.clone()].concat();
        let (actual, recognized) = split_emit_link_tables(Some(1), Some(1), &first, &sum);
        assert!(recognized);
        assert_eq!(actual, &second);
        assert!(!parse_312b_item_links(&first, 1)[0].enabled);
        assert_eq!(parse_312b_item_links(actual, 1)[0].target_idx, 5);
        assert_eq!(
            split_emit_link_tables(Some(1), Some(1), &first, &first),
            (&first[..], true)
        );
        assert_eq!(
            split_emit_link_tables(Some(1), Some(0), &first, &first),
            (&[][..], true)
        );
        assert_eq!(
            split_emit_link_tables(Some(1), None, &first, &first),
            (&first[..], false)
        );
        let mut mismatch = sum.clone();
        mismatch[20] = 6;
        assert_eq!(
            split_emit_link_tables(Some(1), Some(1), &first, &mismatch),
            (&mismatch[..], false)
        );
        assert_eq!(parse_312b_item_links(&sum[..313], 1).len(), 1);
    }
}

#[test]
fn holodisplay_child_links_follow_emit_headers() {
    let data = read_effect("igene1397b_y");
    let root = chunks(&data);
    let mut warnings = vec![];
    let nodes: Vec<_> = chunks(root[0].1)
        .into_iter()
        .filter(|(tag, _)| tag == "Emit")
        .enumerate()
        .map(|(i, (_, d))| parse_emit_chunk(d, 0, d.len(), i, &mut warnings))
        .collect();
    let targets = |i: usize| {
        nodes[i]
            .emit_links
            .iter()
            .filter(|l| l.enabled)
            .map(|l| l.target_idx)
            .collect::<Vec<_>>()
    };
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(targets(0), [1, 2, 3, 4, 7, 8]);
    assert_eq!(targets(4), [5]);
    assert_eq!(super::parse_avfx(&data).sub_emitter_links, 7);
}

#[test]
fn two_retail_emitters_keep_independent_curves_for_shared_particles() {
    let data = read_effect("igene_1591_c1");
    let root = chunks(&data);
    let mut warnings = vec![];
    let emitters: Vec<_> = chunks(root[0].1)
        .into_iter()
        .filter(|(tag, _)| tag == "Emit")
        .enumerate()
        .map(|(i, (_, d))| parse_emit_chunk(d, 0, d.len(), i, &mut warnings))
        .collect();
    let counts: Vec<_> = emitters
        .iter()
        .map(|e| e.ptcl_links.iter().filter(|l| l.enabled).count())
        .collect();
    assert_eq!(counts, [3, 7, 2, 4]);
    let make_sig = |e: &super::ParsedEmit| {
        (
            e.params.pos_curves[1].keys.clone(),
            e.params.scl_curves[1].keys.clone(),
            e.static_tf.pos,
            e.static_tf.scale,
        )
    };
    assert_ne!(make_sig(&emitters[0]), make_sig(&emitters[2]));
    let parsed = super::parse_avfx(&data);
    assert_eq!(parsed.particles.len(), 16);
    for (i, owner) in [(1, 0), (2, 0), (14, 2), (15, 2)] {
        let d = &parsed.particles[i];
        assert_eq!(
            (
                d.emit.pos_curves[1].keys.clone(),
                d.emit.scl_curves[1].keys.clone(),
                d.emit_offset,
                d.emit_scale
            ),
            make_sig(&emitters[owner])
        );
    }
    assert_eq!(parsed.sub_emitter_links, 0);
}

fn encode_chunk(tag: &str, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + payload.len().next_multiple_of(4));
    let mut hdr = [0u8; 4];
    for (i, b) in tag.bytes().rev().take(4).enumerate() {
        hdr[i] = b;
    }
    out.extend_from_slice(&hdr);
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
    while out.len() % 4 != 0 {
        out.push(0);
    }
    out
}

#[test]
fn synthetic_root_lighting_spfr_and_smpl_bcrn_sipt_parse() {
    let build_avfx = |pl1s: i32, pl2s: i32| {
        let mut tc1 = Vec::new();
        tc1.extend_from_slice(&encode_chunk("bEna", &1i32.to_le_bytes()));
        tc1.extend_from_slice(&encode_chunk("TxNo", &0i32.to_le_bytes()));

        let mut data_block = Vec::new();
        // 1-byte bool encoding used by retail `Data.bLgt`
        data_block.extend_from_slice(&encode_chunk("bLgt", &[1u8]));

        let mut smpl = Vec::new();
        smpl.extend_from_slice(&encode_chunk("CCnt", &12i32.to_le_bytes()));
        smpl.extend_from_slice(&encode_chunk("bCrN", &[0u8]));
        smpl.extend_from_slice(&encode_chunk("SIPT", &1i32.to_le_bytes()));
        smpl.extend_from_slice(&encode_chunk("SIDT", &5i32.to_le_bytes()));
        smpl.extend_from_slice(&encode_chunk("SC", &0.5f32.to_le_bytes()));

        let mut ptcl = Vec::new();
        ptcl.extend_from_slice(&encode_chunk("PrVT", &1i32.to_le_bytes()));
        ptcl.extend_from_slice(&encode_chunk("bSCt", &1i32.to_le_bytes()));
        ptcl.extend_from_slice(&encode_chunk("DsSp", &1i32.to_le_bytes()));
        ptcl.extend_from_slice(&encode_chunk("TC1", &tc1));
        ptcl.extend_from_slice(&encode_chunk("Data", &data_block));
        ptcl.extend_from_slice(&encode_chunk("Smpl", &smpl));

        let mut body = Vec::new();
        body.extend_from_slice(&encode_chunk("DLST", &2i32.to_le_bytes()));
        body.extend_from_slice(&encode_chunk("PL1S", &pl1s.to_le_bytes()));
        body.extend_from_slice(&encode_chunk("PL2S", &pl2s.to_le_bytes()));
        body.extend_from_slice(&encode_chunk("SPFR", &0.05f32.to_le_bytes()));
        body.extend_from_slice(&encode_chunk("Tex", b"vfx/test.atex\0"));
        body.extend_from_slice(&encode_chunk("Ptcl", &ptcl));
        encode_chunk("AVFX", &body)
    };

    let lit = super::parse_avfx(&build_avfx(1, 0));
    assert_eq!(lit.dir_light_source_type, 2);
    assert_eq!(lit.point_light1_source, 1);
    assert_eq!(lit.point_light2_source, 0);
    assert!((lit.soft_particle_fade_range - 0.05).abs() < 1e-6);
    assert_eq!(lit.particles.len(), 1);
    let p = &lit.particles[0];
    assert!(p.dir_light_enabled);
    assert!(p.point_light_enabled);
    assert_eq!(p.dir_light_source_type, 2);
    assert_eq!(p.point_light1_source, 1);
    assert_eq!(p.point_light2_source, 0);
    assert!((p.soft_particle_fade_range - 0.05).abs() < 1e-6);
    let s = p.simple.as_ref().expect("expected Smpl");
    assert!(!s.create_new);
    assert_eq!(s.inject_pos_type, 1);
    assert_eq!(s.inject_dir_type, 5);

    let no_pl = super::parse_avfx(&build_avfx(0, 0));
    assert!(no_pl.particles[0].dir_light_enabled);
    assert!(
        !no_pl.particles[0].point_light_enabled,
        "PL1S=0 && PL2S=0 must keep point_light_enabled=false even when bLgt=1"
    );
}

#[test]
fn retail_incense_and_waterfall_root_lighting_and_spfr() {
    let incense = super::parse_avfx(&read_effect("igene_0452_y"));
    assert_eq!(incense.dir_light_source_type, 0);
    assert_eq!(incense.point_light1_source, 0);
    assert_eq!(incense.point_light2_source, 0);
    assert!((incense.soft_particle_fade_range - 0.40).abs() < 1e-3);
    assert!(incense.particles[0].dir_light_enabled);
    assert!(!incense.particles[0].point_light_enabled);
    assert_eq!(incense.particles[0].dir_light_source_type, 0);

    let waterfall = super::parse_avfx(&read_effect("igene_1078f1"));
    assert!((waterfall.soft_particle_fade_range - 0.05).abs() < 1e-3);
    let s3 = waterfall.particles[3]
        .simple
        .as_ref()
        .expect("igene_1078f1 Ptcl[3] Smpl");
    assert!(s3.create_new);
    assert!(s3.scale_rand_link);
    assert_eq!(s3.inject_pos_type, 1);
}
