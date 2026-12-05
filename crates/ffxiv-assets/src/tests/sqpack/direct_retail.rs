use std::fs::File;
use std::io::BufReader;

use physis::Platform;
use physis::sqpack::SqPackData;

use crate::mdl::RawMdl;
use crate::sqpack::{FastSqPack, ModelLods, read_file_direct};
use crate::tests::core_fixtures::game_dir;

/// Retail entries covering every direct-reader path: a parallel-inflated ShPk, small standard
/// files, multi-LOD textures (including a large texture array) and models.
const RETAIL_PATHS: [&str; 9] = [
    "shader/sm5/shpk/bg.shpk",
    "shader/sm5/shpk/characterlegacy.shpk",
    "chara/xls/charamake/human.cmp",
    "chara/common/texture/tile_orb_array.tex",
    "chara/common/texture/transparent.tex",
    "chara/human/c0101/obj/body/b0001/texture/c0101b0001_top_norm.tex",
    "chara/human/c0101/obj/body/b0001/model/c0101b0001_top.mdl",
    "bgcommon/hou/indoor/general/0945/bgparts/fun_b0_m0945.mdl",
    "bgcommon/hou/indoor/general/1495/bgparts/fun_b0_m1495.mdl",
];

fn read_both(fast: &FastSqPack, path: &str) -> Option<(Vec<u8>, Vec<u8>, Vec<u8>)> {
    let loc = fast.locate(path)?;
    let open = || BufReader::new(File::open(loc.dat_path.as_path()).expect("open dat"));
    let physis = SqPackData::read_from_reader(Platform::Win32, &mut open(), loc.offset)
        .unwrap_or_else(|e| panic!("physis read {path}: {e:?}"));
    let all = read_file_direct(&mut open(), loc.offset, ModelLods::All)
        .unwrap_or_else(|e| panic!("direct read {path}: {e:#}"));
    let lod0 = read_file_direct(&mut open(), loc.offset, ModelLods::Lod0)
        .unwrap_or_else(|e| panic!("direct LOD0 read {path}: {e:#}"));
    Some((physis, all, lod0))
}

#[test]
fn retail_direct_reader_matches_physis() {
    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let fast = FastSqPack::open_game_dir(game_dir());
    let mut checked = 0;
    for path in RETAIL_PATHS {
        let Some((physis, all, lod0)) = read_both(&fast, path) else {
            continue;
        };
        checked += 1;
        assert!(all == physis, "{path}: direct output differs from physis");
        if path.ends_with(".mdl") {
            let full = RawMdl::parse(&physis).expect("parse full MDL");
            let trimmed = RawMdl::parse(&lod0).expect("parse LOD0 MDL");
            assert!(lod0.len() <= physis.len(), "{path}: LOD0 output grew");
            assert_eq!(trimmed.lod0_vb, full.lod0_vb, "{path}: LOD0 VB");
            assert_eq!(trimmed.lod0_ib, full.lod0_ib, "{path}: LOD0 IB");
            assert_eq!(
                trimmed.material_names, full.material_names,
                "{path}: materials"
            );
            assert_eq!(trimmed.meshes.len(), full.meshes.len(), "{path}: meshes");
            assert_eq!(trimmed.bounds_min, full.bounds_min, "{path}: bounds");
        } else {
            assert!(
                lod0 == physis,
                "{path}: non-model output must not depend on LOD mode"
            );
        }
    }
    assert!(checked >= 7, "only {checked} retail paths found");
}
