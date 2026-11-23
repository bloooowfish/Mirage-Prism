use super::{decode_tag, links::*, parse_emit_chunk};
use crate::assets::GameAssets;
use std::path::Path;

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

fn read_effect(name: &str) -> Option<Vec<u8>> {
    let path = Path::new(crate::cli::DEFAULT_GAME_DIR);
    if !path.exists() {
        return None;
    }
    let mut assets = GameAssets::open(path).unwrap();
    Some(
        ["ind1", "ind2"]
            .into_iter()
            .find_map(|dir| {
                assets.try_read_bytes(&format!(
                    "bgcommon/hou/common/vfx_hou_{dir}/eff/{name}.avfx"
                ))
            })
            .expect("known retail AVFX"),
    )
}

#[test]
fn normalize_independent_and_cumulative_link_tables() {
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

#[test]
fn holodisplay_child_links_follow_emit_headers() {
    let Some(data) = read_effect("igene1397b_y") else {
        return;
    };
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
