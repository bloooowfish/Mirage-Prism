use crate::tests::fixtures::game_dir;

#[cfg(any(debug_assertions, feature = "debug-compare"))]
#[test]
fn debug_compare_aob_matches_retail_758_exe() {
    use crate::debug_compare::ffxiv_sync::{
        FfxivResolvedRvas, resolve_cam_mgr_rva_from_pe_bytes, resolve_ffxiv_rvas_from_pe_bytes,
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
        }
    );
}
