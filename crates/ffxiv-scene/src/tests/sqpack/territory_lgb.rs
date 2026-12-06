use physis::layer::LayerEntryData;
use physis::lgb::Lgb;
use physis::{Platform, ReadableFile};

use crate::assets::{GameAssets, normalize_path};
use crate::scene::builder::prefetch::{SgbRefs, collect_layer_refs};
use crate::scene::territory_lgb::{lgb_parse_threads, parse_lgb_parallel};
use crate::tests::core_fixtures::game_dir;

/// Housing outdoor territories, including the large `f1h1` (340) LGB.
const TERRITORIES: [u16; 3] = [339, 340, 341];

fn territory_lgb_bytes(assets: &mut GameAssets, territory: u16) -> Vec<u8> {
    let bg = assets.territory_bg[&territory].clone();
    let dir = bg.rsplit_once('/').map_or(bg.as_str(), |(dir, _)| dir);
    assets
        .read_bytes(&format!("bg/{dir}/bg.lgb"))
        .expect("read territory LGB")
}

/// The previous first-seen, linear-scan collection, kept as the reference.
fn reference_refs(lgb: &Lgb) -> SgbRefs {
    let mut refs = SgbRefs::default();
    for layer in lgb.chunks.iter().flat_map(|c| c.layers.iter()) {
        for obj in &layer.objects {
            let (raw, out) = match &obj.data {
                LayerEntryData::BgPart(bg) => (&bg.asset_path.value, &mut refs.mdls),
                LayerEntryData::SharedGroup(sg) => (&sg.asset_path.value, &mut refs.child_sgbs),
                _ => continue,
            };
            let path = normalize_path(raw);
            if !path.is_empty() && !out.contains(&path) {
                out.push(path);
            }
        }
    }
    refs
}

#[test]
fn territory_lgb_parallel_parse_and_refs_match_serial() {
    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let mut assets = GameAssets::open(game_dir()).expect("open GameAssets");
    for territory in TERRITORIES {
        let bytes = territory_lgb_bytes(&mut assets, territory);
        let serial = Lgb::from_existing(Platform::Win32, &bytes).expect("serial parse");
        let parallel =
            parse_lgb_parallel(&bytes, lgb_parse_threads().max(2)).expect("parallel parse");
        assert_eq!(parallel.chunks.len(), serial.chunks.len(), "{territory}");
        for (a, b) in parallel.chunks.iter().zip(&serial.chunks) {
            assert_eq!(a.layer_group_id, b.layer_group_id, "{territory}");
            assert_eq!(a.name, b.name, "{territory}");
            assert!(a.layers == b.layers, "territory {territory} layers differ");
        }

        let mut refs = SgbRefs::default();
        for chunk in &serial.chunks {
            collect_layer_refs(&chunk.layers, &mut refs);
        }
        assert_eq!(refs, reference_refs(&serial), "{territory}");
    }
}
