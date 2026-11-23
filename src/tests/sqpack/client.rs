use crate::tests::fixtures::game_dir;

#[cfg(any(debug_assertions, feature = "debug-compare"))]
#[test]
fn debug_compare_aob_matches_retail_758_exe() {
    use crate::debug_compare::ffxiv_sync::{
        CAM_MGR_AOB, ENV_MGR_AOB, FRAMEWORK_AOB, FfxivResolvedRvas, GAME_MAIN_AOB,
        GRAPHICS_CONFIG_AOB, HOUSING_MGR_AOB, WEATHER_MGR_AOB, count_aob_matches,
        parse_pe_text_section, resolve_cam_mgr_rva_from_pe_bytes, resolve_ffxiv_rvas_from_pe_bytes,
    };

    let exe_path = game_dir().join("ffxiv_dx11.exe");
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
            env_mgr: Some(0x0290_b4a0),
            weather_mgr: Some(0x028c_4b90),
            graphics_config: Some(0x0290_b470),
            game_main: Some(0x02aa_9be8),
        }
    );

    // Verify all 7 AOB patterns match uniquely (exactly 1 hit) across .text.
    let (_text_rva, text_size) = parse_pe_text_section(&bytes[..0x1000]).expect("parse .text");
    let text_slice = &bytes[0x400..0x400 + (text_size as usize).min(bytes.len() - 0x400)];
    for (name, pat) in [
        ("CAM_MGR_AOB", CAM_MGR_AOB.as_slice()),
        ("FRAMEWORK_AOB", FRAMEWORK_AOB.as_slice()),
        ("HOUSING_MGR_AOB", HOUSING_MGR_AOB.as_slice()),
        ("ENV_MGR_AOB", ENV_MGR_AOB.as_slice()),
        ("WEATHER_MGR_AOB", WEATHER_MGR_AOB.as_slice()),
        ("GRAPHICS_CONFIG_AOB", GRAPHICS_CONFIG_AOB.as_slice()),
        ("GAME_MAIN_AOB", GAME_MAIN_AOB.as_slice()),
    ] {
        assert_eq!(
            count_aob_matches(text_slice, pat),
            1,
            "{name} must match uniquely in 7.58 .text"
        );
    }
}
