use crate::assets::GameAssets;
use crate::assets::mdl::RawMdl;
use crate::assets::mtrl::MtrlFile;
use crate::assets::shpk::PASS_G_OPAQUE;
use crate::assets::shpk::ShpkPackage;
use crate::assets::spm::build_shader_type_table;
use crate::scene::resolve_mdl_material_path;
use crate::tests::core_fixtures::game_dir;
use sha2::{Digest, Sha256};

#[path = "dxbc.rs"]
mod dxbc;

fn find_spm_bytes(assets: &mut GameAssets, file: &str) -> (String, Vec<u8>) {
    let full = format!("common/graphics/{file}");
    let bytes = assets
        .read_bytes(&full)
        .unwrap_or_else(|e| panic!("Could not read SPM {full}: {e}"));
    (full, bytes)
}

#[test]
fn spm_matches_retail_sha256() {
    let game = game_dir();
    assert!(game.exists(), "Missing retail game dir: {}", game.display());
    let mut assets = GameAssets::open(game).expect("open GameAssets");

    let (p0, common) = find_spm_bytes(&mut assets, "common_shader_param.spm");
    let (p1, chara) = find_spm_bytes(&mut assets, "chara_shader_param.spm");
    let (p2, bg) = find_spm_bytes(&mut assets, "bg_shader_param.spm");
    println!("[test] SPM paths: {p0}, {p1}, {p2}");
    assert_eq!(
        format!("{:x}", Sha256::digest(&common)),
        crate::tests::core_fixtures::COMMON_SPM_758_SHA256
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
    let game = game_dir();
    assert!(game.exists(), "Missing retail game dir: {}", game.display());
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

    let mtrl_path = resolve_mdl_material_path(&mut assets, table_mdl_path, &mdl.material_names[0]);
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
fn dxbc_discard_scanner_matches_retail_shaders() {
    let dir = game_dir();
    assert!(dir.exists(), "Required fixture missing: {}", dir.display());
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
fn quick_no_assets_r12_bg_shpk_feature_keys() {
    use crate::assets::shpk::{
        BG_KEY_APPLY_DETAIL_MAP, BG_KEY_APPLY_DITHER_CLIP, BG_KEY_APPLY_WAVING_ANIM,
        BG_KEY_GET_NORMAL_MAP, BG_KEY_GET_VELOCITY, BG_VAL_DETAIL_MAP_DISABLE,
        BG_VAL_DETAIL_MAP_ENABLE, BG_VAL_DITHER_CLIP_ON, BG_VAL_NORMAL_MAP_ON,
        BG_VAL_NORMAL_MAP_PARALLAX, BG_VAL_VELOCITY_MOVABLE, BG_VAL_WAVING_ANIM_ON,
    };
    use crate::renderer::build_bg_scene_overrides;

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
}

#[test]
fn r12_bg_shpk_feature_keys() {
    use crate::assets::shpk::{
        BG_KEY_APPLY_DETAIL_MAP, BG_KEY_GET_NORMAL_MAP, BG_VAL_DETAIL_MAP_DISABLE,
        BG_VAL_DETAIL_MAP_ENABLE, BG_VAL_NORMAL_MAP_OFF, BG_VAL_NORMAL_MAP_ON,
        BG_VAL_NORMAL_MAP_PARALLAX,
    };
    use crate::renderer::dxbc_ps_output_count;
    let dir = game_dir();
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

struct ShadowPcfCase {
    shpk_name: &'static str,
    indices: [u32; 3],
    expect_ao: bool,
    expected_extra: Option<&'static str>,
    softness_val: u32,
}

const KEY_SHADOW_SOFTNESS: u32 = 0xA89D_89F0;
const VAL_PCF_1TAP: u32 = 0x749F_8AB2;
const VAL_PCF_9TAP: u32 = 0x9915_3FF0;
const VAL_PCF_15TAP: u32 = 0x74FB_E677;

const fn pcf_case(
    shpk_name: &'static str,
    indices: [u32; 3],
    expect_ao: bool,
    expected_extra: Option<&'static str>,
    softness_val: u32,
) -> ShadowPcfCase {
    ShadowPcfCase {
        shpk_name,
        indices,
        expect_ao,
        expected_extra,
        softness_val,
    }
}

fn verify_shadow_pcf_case(assets: &mut GameAssets, case: &ShadowPcfCase) {
    let path = format!("shader/sm5/shpk/{}", case.shpk_name);
    let bytes = assets.read_bytes(&path).unwrap();
    let pkg = ShpkPackage::parse(&path, &bytes).unwrap();
    let softness_key_pos = pkg
        .scene_keys
        .iter()
        .position(|k| k.id == KEY_SHADOW_SOFTNESS)
        .unwrap_or_else(|| panic!("{} missing ShadowSoftness key", case.shpk_name));

    for ps_idx in case.indices {
        let ps = pkg
            .pixel_shaders
            .get(ps_idx as usize)
            .unwrap_or_else(|| panic!("{} PS[{ps_idx}] out of bounds", case.shpk_name));
        assert!(
            !ps.bytecode.is_empty(),
            "{} PS[{ps_idx}] empty",
            case.shpk_name
        );
        let has_occ = ps.textures.iter().any(|t| t.name == "g_SamplerOcclusion");
        assert_eq!(
            has_occ, case.expect_ao,
            "{} PS[{ps_idx}] AO mismatch",
            case.shpk_name
        );
        let shadow_slot = if case.expect_ao { 9 } else { 7 };
        assert!(
            ps.textures
                .iter()
                .any(|t| t.slot == shadow_slot && t.name.contains("Shadow")),
            "{} PS[{ps_idx}] missing shadow texture at t{shadow_slot}",
            case.shpk_name
        );
        if let Some(extra_substr) = case.expected_extra {
            assert!(
                ps.textures
                    .iter()
                    .any(|t| t.slot == shadow_slot + 1 && t.name.contains(extra_substr)),
                "{} PS[{ps_idx}] missing {extra_substr} at t{}",
                case.shpk_name,
                shadow_slot + 1
            );
        }
        assert!(
            ps.cbs.iter().any(|c| c.slot == 5),
            "{} PS[{ps_idx}] missing omni shadow CB at b5",
            case.shpk_name
        );
        let matched_softness = (0..pkg.nodes.len()).any(|ni| {
            let node = &pkg.nodes[ni];
            node.scene_key_values.get(softness_key_pos).copied() == Some(case.softness_val)
                && node.passes.iter().any(|p| p.ps_index == ps_idx)
        });
        assert!(
            matched_softness,
            "{} PS[{ps_idx}] is not referenced by ShadowSoftness {:#010x}",
            case.shpk_name, case.softness_val
        );
    }
}

const SHADOW_PCF_CASES: &[ShadowPcfCase] = {
    use crate::native_passes::*;
    &[
        pcf_case(
            "pointlighting.shpk",
            POINT_SHADOW_WEAK_PS_INDICES,
            true,
            Some("Shadow"),
            VAL_PCF_1TAP,
        ),
        pcf_case(
            "pointlighting.shpk",
            POINT_SHADOW_WEAK_NOAO_PS_INDICES,
            false,
            Some("Shadow"),
            VAL_PCF_1TAP,
        ),
        pcf_case(
            "pointlighting.shpk",
            POINT_SHADOW_PS_INDICES,
            true,
            Some("Shadow"),
            VAL_PCF_9TAP,
        ),
        pcf_case(
            "pointlighting.shpk",
            POINT_SHADOW_NOAO_PS_INDICES,
            false,
            Some("Shadow"),
            VAL_PCF_9TAP,
        ),
        pcf_case(
            "pointlighting.shpk",
            POINT_SHADOW_STRONGEST_PS_INDICES,
            true,
            Some("Shadow"),
            VAL_PCF_15TAP,
        ),
        pcf_case(
            "pointlighting.shpk",
            POINT_SHADOW_STRONGEST_NOAO_PS_INDICES,
            false,
            Some("Shadow"),
            VAL_PCF_15TAP,
        ),
        pcf_case(
            "spotlighting.shpk",
            SPOT_SHADOW_WEAK_PS_INDICES,
            true,
            None,
            VAL_PCF_1TAP,
        ),
        pcf_case(
            "spotlighting.shpk",
            SPOT_SHADOW_WEAK_NOAO_PS_INDICES,
            false,
            None,
            VAL_PCF_1TAP,
        ),
        pcf_case(
            "spotlighting.shpk",
            SPOT_HARD_SHADOW_WEAK_PS_INDICES,
            true,
            None,
            VAL_PCF_1TAP,
        ),
        pcf_case(
            "spotlighting.shpk",
            SPOT_HARD_SHADOW_WEAK_NOAO_PS_INDICES,
            false,
            None,
            VAL_PCF_1TAP,
        ),
        pcf_case(
            "spotlighting.shpk",
            SPOT_SHADOW_PS_INDICES,
            true,
            None,
            VAL_PCF_9TAP,
        ),
        pcf_case(
            "spotlighting.shpk",
            SPOT_SHADOW_NOAO_PS_INDICES,
            false,
            None,
            VAL_PCF_9TAP,
        ),
        pcf_case(
            "spotlighting.shpk",
            SPOT_HARD_SHADOW_PS_INDICES,
            true,
            None,
            VAL_PCF_9TAP,
        ),
        pcf_case(
            "spotlighting.shpk",
            SPOT_HARD_SHADOW_NOAO_PS_INDICES,
            false,
            None,
            VAL_PCF_9TAP,
        ),
        pcf_case(
            "spotlighting.shpk",
            SPOT_SHADOW_STRONGEST_PS_INDICES,
            true,
            None,
            VAL_PCF_15TAP,
        ),
        pcf_case(
            "spotlighting.shpk",
            SPOT_SHADOW_STRONGEST_NOAO_PS_INDICES,
            false,
            None,
            VAL_PCF_15TAP,
        ),
        pcf_case(
            "spotlighting.shpk",
            SPOT_HARD_SHADOW_STRONGEST_PS_INDICES,
            true,
            None,
            VAL_PCF_15TAP,
        ),
        pcf_case(
            "spotlighting.shpk",
            SPOT_HARD_SHADOW_STRONGEST_NOAO_PS_INDICES,
            false,
            None,
            VAL_PCF_15TAP,
        ),
        pcf_case(
            "planelighting.shpk",
            PLANE_SHADOW_WEAK_PS_INDICES,
            true,
            None,
            VAL_PCF_1TAP,
        ),
        pcf_case(
            "planelighting.shpk",
            PLANE_SHADOW_WEAK_NOAO_PS_INDICES,
            false,
            None,
            VAL_PCF_1TAP,
        ),
        pcf_case(
            "planelighting.shpk",
            PLANE_SHADOW_GOBO_WEAK_PS_INDICES,
            true,
            Some("g_SamplerLight"),
            VAL_PCF_1TAP,
        ),
        pcf_case(
            "planelighting.shpk",
            PLANE_SHADOW_GOBO_WEAK_NOAO_PS_INDICES,
            false,
            Some("g_SamplerLight"),
            VAL_PCF_1TAP,
        ),
        pcf_case(
            "planelighting.shpk",
            PLANE_SHADOW_PS_INDICES,
            true,
            None,
            VAL_PCF_9TAP,
        ),
        pcf_case(
            "planelighting.shpk",
            PLANE_SHADOW_NOAO_PS_INDICES,
            false,
            None,
            VAL_PCF_9TAP,
        ),
        pcf_case(
            "planelighting.shpk",
            PLANE_SHADOW_GOBO_PS_INDICES,
            true,
            Some("g_SamplerLight"),
            VAL_PCF_9TAP,
        ),
        pcf_case(
            "planelighting.shpk",
            PLANE_SHADOW_GOBO_NOAO_PS_INDICES,
            false,
            Some("g_SamplerLight"),
            VAL_PCF_9TAP,
        ),
        pcf_case(
            "planelighting.shpk",
            PLANE_SHADOW_STRONGEST_PS_INDICES,
            true,
            None,
            VAL_PCF_15TAP,
        ),
        pcf_case(
            "planelighting.shpk",
            PLANE_SHADOW_STRONGEST_NOAO_PS_INDICES,
            false,
            None,
            VAL_PCF_15TAP,
        ),
        pcf_case(
            "planelighting.shpk",
            PLANE_SHADOW_GOBO_STRONGEST_PS_INDICES,
            true,
            Some("g_SamplerLight"),
            VAL_PCF_15TAP,
        ),
        pcf_case(
            "planelighting.shpk",
            PLANE_SHADOW_GOBO_STRONGEST_NOAO_PS_INDICES,
            false,
            Some("g_SamplerLight"),
            VAL_PCF_15TAP,
        ),
        pcf_case(
            "linelighting.shpk",
            LINE_SHADOW_WEAK_PS_INDICES,
            true,
            Some("Shadow"),
            VAL_PCF_1TAP,
        ),
        pcf_case(
            "linelighting.shpk",
            LINE_SHADOW_WEAK_NOAO_PS_INDICES,
            false,
            Some("Shadow"),
            VAL_PCF_1TAP,
        ),
        pcf_case(
            "linelighting.shpk",
            LINE_SHADOW_PS_INDICES,
            true,
            Some("Shadow"),
            VAL_PCF_9TAP,
        ),
        pcf_case(
            "linelighting.shpk",
            LINE_SHADOW_NOAO_PS_INDICES,
            false,
            Some("Shadow"),
            VAL_PCF_9TAP,
        ),
    ]
};

#[test]
fn local_light_shadow_pcf_indices_match_retail_shpk_nodes_and_bindings() {
    let dir = game_dir();
    assert!(dir.exists(), "Required fixture missing: {}", dir.display());
    let mut assets = GameAssets::open(dir).unwrap();
    for case in SHADOW_PCF_CASES {
        verify_shadow_pcf_case(&mut assets, case);
    }
}
